#define VK_NO_PROTOTYPES
#define VK_USE_PLATFORM_WAYLAND_KHR

#include <math.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <syslog.h>
#include <time.h>
#include <vulkan/vulkan.h>
#include <wayland-client.h>

#include "triangle_frag.h"
#include "triangle_vert.h"
#include "xdg-shell-client-protocol.h"

#define TITLE "Hello Vulkan"
#define APP_ID "hello-vulkan"
#define INITIAL_WIDTH 480
#define INITIAL_HEIGHT 360
#define MAX_IMAGES 8
#define REPORT_SECONDS 1.0
#define TURNS_PER_SECOND 0.25f

PFN_vkVoidFunction vk_icdGetInstanceProcAddr(VkInstance instance, const char *name);

#define GLOBAL_FUNCTIONS(X) \
	X(vkCreateInstance)

#define INSTANCE_FUNCTIONS(X) \
	X(vkDestroyInstance) \
	X(vkEnumeratePhysicalDevices) \
	X(vkGetPhysicalDeviceProperties) \
	X(vkGetPhysicalDeviceQueueFamilyProperties) \
	X(vkGetPhysicalDeviceSurfaceSupportKHR) \
	X(vkGetPhysicalDeviceSurfaceCapabilitiesKHR) \
	X(vkGetPhysicalDeviceSurfaceFormatsKHR) \
	X(vkCreateWaylandSurfaceKHR) \
	X(vkDestroySurfaceKHR) \
	X(vkCreateDevice) \
	X(vkGetDeviceProcAddr)

#define DEVICE_FUNCTIONS(X) \
	X(vkDestroyDevice) \
	X(vkGetDeviceQueue) \
	X(vkDeviceWaitIdle) \
	X(vkCreateSwapchainKHR) \
	X(vkDestroySwapchainKHR) \
	X(vkGetSwapchainImagesKHR) \
	X(vkAcquireNextImageKHR) \
	X(vkQueuePresentKHR) \
	X(vkQueueSubmit) \
	X(vkCreateImageView) \
	X(vkDestroyImageView) \
	X(vkCreateRenderPass) \
	X(vkDestroyRenderPass) \
	X(vkCreateFramebuffer) \
	X(vkDestroyFramebuffer) \
	X(vkCreateShaderModule) \
	X(vkDestroyShaderModule) \
	X(vkCreatePipelineLayout) \
	X(vkDestroyPipelineLayout) \
	X(vkCreateGraphicsPipelines) \
	X(vkDestroyPipeline) \
	X(vkCreateCommandPool) \
	X(vkDestroyCommandPool) \
	X(vkAllocateCommandBuffers) \
	X(vkResetCommandBuffer) \
	X(vkBeginCommandBuffer) \
	X(vkEndCommandBuffer) \
	X(vkCmdBeginRenderPass) \
	X(vkCmdEndRenderPass) \
	X(vkCmdBindPipeline) \
	X(vkCmdPushConstants) \
	X(vkCmdSetViewport) \
	X(vkCmdSetScissor) \
	X(vkCmdDraw) \
	X(vkCreateSemaphore) \
	X(vkDestroySemaphore) \
	X(vkCreateFence) \
	X(vkDestroyFence) \
	X(vkWaitForFences) \
	X(vkResetFences)

#define DECLARE(name) static PFN_##name name;
GLOBAL_FUNCTIONS(DECLARE)
INSTANCE_FUNCTIONS(DECLARE)
DEVICE_FUNCTIONS(DECLARE)

struct push {
	float angle;
	float aspect;
};

struct window {
	struct wl_display *display;
	struct wl_compositor *compositor;
	struct xdg_wm_base *shell;
	struct wl_surface *surface;
	struct xdg_surface *xdg_surface;
	struct xdg_toplevel *toplevel;
	uint32_t width;
	uint32_t height;
	bool configured;
	bool resized;
	bool closed;
};

struct swapchain {
	VkSwapchainKHR handle;
	VkExtent2D extent;
	uint32_t count;
	VkImageView views[MAX_IMAGES];
	VkFramebuffer framebuffers[MAX_IMAGES];
	VkSemaphore rendered[MAX_IMAGES];
};

struct renderer {
	VkInstance instance;
	VkSurfaceKHR surface;
	VkPhysicalDevice gpu;
	VkDevice device;
	VkQueue queue;
	uint32_t family;
	VkSurfaceFormatKHR format;
	VkRenderPass pass;
	VkPipelineLayout layout;
	VkPipeline pipeline;
	VkCommandPool pool;
	VkCommandBuffer commands;
	VkSemaphore acquired;
	VkFence done;
	struct swapchain chain;
};

static void fail(const char *what, VkResult result) {
	syslog(LOG_ERR, "%s failed (%d)", what, (int)result);
	exit(1);
}

static void check(const char *what, VkResult result) {
	if (result != VK_SUCCESS)
		fail(what, result);
}

static void ping(void *data, struct xdg_wm_base *shell, uint32_t serial) {
	(void)data;
	xdg_wm_base_pong(shell, serial);
}

static const struct xdg_wm_base_listener shell_listener = {.ping = ping};

static void surface_configure(void *data, struct xdg_surface *surface, uint32_t serial) {
	struct window *w = data;
	xdg_surface_ack_configure(surface, serial);
	w->configured = true;
}

static const struct xdg_surface_listener surface_listener = {.configure = surface_configure};

static void toplevel_configure(void *data, struct xdg_toplevel *toplevel, int32_t width, int32_t height,
		struct wl_array *states) {
	struct window *w = data;
	(void)toplevel;
	(void)states;
	if (width > 0 && height > 0 && ((uint32_t)width != w->width || (uint32_t)height != w->height)) {
		w->width = (uint32_t)width;
		w->height = (uint32_t)height;
		w->resized = true;
	}
}

static void toplevel_close(void *data, struct xdg_toplevel *toplevel) {
	struct window *w = data;
	(void)toplevel;
	w->closed = true;
}

static void toplevel_bounds(void *data, struct xdg_toplevel *toplevel, int32_t width, int32_t height) {
	(void)data;
	(void)toplevel;
	(void)width;
	(void)height;
}

static void toplevel_capabilities(void *data, struct xdg_toplevel *toplevel, struct wl_array *capabilities) {
	(void)data;
	(void)toplevel;
	(void)capabilities;
}

static const struct xdg_toplevel_listener toplevel_listener = {
	.configure = toplevel_configure,
	.close = toplevel_close,
	.configure_bounds = toplevel_bounds,
	.wm_capabilities = toplevel_capabilities,
};

static void global(void *data, struct wl_registry *registry, uint32_t name, const char *interface, uint32_t version) {
	struct window *w = data;
	(void)version;
	if (strcmp(interface, wl_compositor_interface.name) == 0)
		w->compositor = wl_registry_bind(registry, name, &wl_compositor_interface, 4);
	else if (strcmp(interface, xdg_wm_base_interface.name) == 0)
		w->shell = wl_registry_bind(registry, name, &xdg_wm_base_interface, 1);
}

static void global_remove(void *data, struct wl_registry *registry, uint32_t name) {
	(void)data;
	(void)registry;
	(void)name;
}

static const struct wl_registry_listener registry_listener = {.global = global, .global_remove = global_remove};

static void open_window(struct window *w) {
	*w = (struct window){.width = INITIAL_WIDTH, .height = INITIAL_HEIGHT};
	w->display = wl_display_connect(NULL);
	if (!w->display) {
		syslog(LOG_ERR, "no Wayland display");
		exit(1);
	}
	struct wl_registry *registry = wl_display_get_registry(w->display);
	wl_registry_add_listener(registry, &registry_listener, w);
	wl_display_roundtrip(w->display);
	if (!w->compositor || !w->shell) {
		syslog(LOG_ERR, "the compositor lacks wl_compositor or xdg_wm_base");
		exit(1);
	}
	xdg_wm_base_add_listener(w->shell, &shell_listener, w);
	w->surface = wl_compositor_create_surface(w->compositor);
	w->xdg_surface = xdg_wm_base_get_xdg_surface(w->shell, w->surface);
	xdg_surface_add_listener(w->xdg_surface, &surface_listener, w);
	w->toplevel = xdg_surface_get_toplevel(w->xdg_surface);
	xdg_toplevel_add_listener(w->toplevel, &toplevel_listener, w);
	xdg_toplevel_set_title(w->toplevel, TITLE);
	xdg_toplevel_set_app_id(w->toplevel, APP_ID);
	wl_surface_commit(w->surface);
	while (!w->configured && wl_display_dispatch(w->display) != -1)
		;
	w->resized = false;
}

static void load_instance_functions(VkInstance instance) {
#define LOAD(name) name = (PFN_##name)vk_icdGetInstanceProcAddr(instance, #name);
	INSTANCE_FUNCTIONS(LOAD)
#undef LOAD
}

static void load_device_functions(VkDevice device) {
#define LOAD(name) name = (PFN_##name)vkGetDeviceProcAddr(device, #name);
	DEVICE_FUNCTIONS(LOAD)
#undef LOAD
}

static void create_instance(struct renderer *r, struct window *w) {
#define LOAD(name) name = (PFN_##name)vk_icdGetInstanceProcAddr(VK_NULL_HANDLE, #name);
	GLOBAL_FUNCTIONS(LOAD)
#undef LOAD
	const char *extensions[] = {VK_KHR_SURFACE_EXTENSION_NAME, VK_KHR_WAYLAND_SURFACE_EXTENSION_NAME};
	VkApplicationInfo app = {
		.sType = VK_STRUCTURE_TYPE_APPLICATION_INFO,
		.pApplicationName = APP_ID,
		.apiVersion = VK_API_VERSION_1_1,
	};
	VkInstanceCreateInfo info = {
		.sType = VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO,
		.pApplicationInfo = &app,
		.enabledExtensionCount = 2,
		.ppEnabledExtensionNames = extensions,
	};
	check("vkCreateInstance", vkCreateInstance(&info, NULL, &r->instance));
	load_instance_functions(r->instance);
	VkWaylandSurfaceCreateInfoKHR surface = {
		.sType = VK_STRUCTURE_TYPE_WAYLAND_SURFACE_CREATE_INFO_KHR,
		.display = w->display,
		.surface = w->surface,
	};
	check("vkCreateWaylandSurfaceKHR", vkCreateWaylandSurfaceKHR(r->instance, &surface, NULL, &r->surface));
}

static bool find_family(struct renderer *r, VkPhysicalDevice gpu) {
	VkQueueFamilyProperties families[16];
	uint32_t count = 16;
	vkGetPhysicalDeviceQueueFamilyProperties(gpu, &count, families);
	for (uint32_t i = 0; i < count; i++) {
		VkBool32 present = VK_FALSE;
		vkGetPhysicalDeviceSurfaceSupportKHR(gpu, i, r->surface, &present);
		if ((families[i].queueFlags & VK_QUEUE_GRAPHICS_BIT) && present) {
			r->family = i;
			return true;
		}
	}
	return false;
}

static void choose_gpu(struct renderer *r) {
	VkPhysicalDevice gpus[4];
	uint32_t count = 4;
	VkResult listed = vkEnumeratePhysicalDevices(r->instance, &count, gpus);
	if (listed != VK_SUCCESS && listed != VK_INCOMPLETE)
		fail("vkEnumeratePhysicalDevices", listed);
	for (uint32_t i = 0; i < count; i++) {
		if (find_family(r, gpus[i])) {
			r->gpu = gpus[i];
			VkPhysicalDeviceProperties properties;
			vkGetPhysicalDeviceProperties(r->gpu, &properties);
			syslog(LOG_INFO, "drawing with %s, Vulkan %u.%u", properties.deviceName,
				VK_API_VERSION_MAJOR(properties.apiVersion), VK_API_VERSION_MINOR(properties.apiVersion));
			return;
		}
	}
	fail("finding a device that can present to Wayland", VK_ERROR_INITIALIZATION_FAILED);
}

static void create_device(struct renderer *r) {
	float priority = 1.0f;
	VkDeviceQueueCreateInfo queue = {
		.sType = VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO,
		.queueFamilyIndex = r->family,
		.queueCount = 1,
		.pQueuePriorities = &priority,
	};
	const char *extensions[] = {VK_KHR_SWAPCHAIN_EXTENSION_NAME};
	VkDeviceCreateInfo info = {
		.sType = VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO,
		.queueCreateInfoCount = 1,
		.pQueueCreateInfos = &queue,
		.enabledExtensionCount = 1,
		.ppEnabledExtensionNames = extensions,
	};
	check("vkCreateDevice", vkCreateDevice(r->gpu, &info, NULL, &r->device));
	load_device_functions(r->device);
	vkGetDeviceQueue(r->device, r->family, 0, &r->queue);
}

static void choose_format(struct renderer *r) {
	VkSurfaceFormatKHR formats[32];
	uint32_t count = 32;
	VkResult listed = vkGetPhysicalDeviceSurfaceFormatsKHR(r->gpu, r->surface, &count, formats);
	if ((listed != VK_SUCCESS && listed != VK_INCOMPLETE) || count == 0)
		fail("vkGetPhysicalDeviceSurfaceFormatsKHR", listed);
	r->format = formats[0];
	for (uint32_t i = 0; i < count; i++) {
		if (formats[i].format == VK_FORMAT_B8G8R8A8_SRGB)
			r->format = formats[i];
	}
}

static VkShaderModule shader(VkDevice device, const uint32_t *code, size_t bytes) {
	VkShaderModuleCreateInfo info = {
		.sType = VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO,
		.codeSize = bytes,
		.pCode = code,
	};
	VkShaderModule module;
	check("vkCreateShaderModule", vkCreateShaderModule(device, &info, NULL, &module));
	return module;
}

static void create_render_pass(struct renderer *r) {
	VkAttachmentDescription color = {
		.format = r->format.format,
		.samples = VK_SAMPLE_COUNT_1_BIT,
		.loadOp = VK_ATTACHMENT_LOAD_OP_CLEAR,
		.storeOp = VK_ATTACHMENT_STORE_OP_STORE,
		.stencilLoadOp = VK_ATTACHMENT_LOAD_OP_DONT_CARE,
		.stencilStoreOp = VK_ATTACHMENT_STORE_OP_DONT_CARE,
		.initialLayout = VK_IMAGE_LAYOUT_UNDEFINED,
		.finalLayout = VK_IMAGE_LAYOUT_PRESENT_SRC_KHR,
	};
	VkAttachmentReference target = {.attachment = 0, .layout = VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL};
	VkSubpassDescription subpass = {
		.pipelineBindPoint = VK_PIPELINE_BIND_POINT_GRAPHICS,
		.colorAttachmentCount = 1,
		.pColorAttachments = &target,
	};
	VkSubpassDependency dependency = {
		.srcSubpass = VK_SUBPASS_EXTERNAL,
		.dstSubpass = 0,
		.srcStageMask = VK_PIPELINE_STAGE_COLOR_ATTACHMENT_OUTPUT_BIT,
		.dstStageMask = VK_PIPELINE_STAGE_COLOR_ATTACHMENT_OUTPUT_BIT,
		.dstAccessMask = VK_ACCESS_COLOR_ATTACHMENT_WRITE_BIT,
	};
	VkRenderPassCreateInfo info = {
		.sType = VK_STRUCTURE_TYPE_RENDER_PASS_CREATE_INFO,
		.attachmentCount = 1,
		.pAttachments = &color,
		.subpassCount = 1,
		.pSubpasses = &subpass,
		.dependencyCount = 1,
		.pDependencies = &dependency,
	};
	check("vkCreateRenderPass", vkCreateRenderPass(r->device, &info, NULL, &r->pass));
}

static void create_pipeline(struct renderer *r) {
	VkPushConstantRange range = {.stageFlags = VK_SHADER_STAGE_VERTEX_BIT, .size = sizeof(struct push)};
	VkPipelineLayoutCreateInfo layout = {
		.sType = VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO,
		.pushConstantRangeCount = 1,
		.pPushConstantRanges = &range,
	};
	check("vkCreatePipelineLayout", vkCreatePipelineLayout(r->device, &layout, NULL, &r->layout));
	VkShaderModule vertex = shader(r->device, triangle_vert, sizeof(triangle_vert));
	VkShaderModule fragment = shader(r->device, triangle_frag, sizeof(triangle_frag));
	VkPipelineShaderStageCreateInfo stages[] = {
		{
			.sType = VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO,
			.stage = VK_SHADER_STAGE_VERTEX_BIT,
			.module = vertex,
			.pName = "main",
		},
		{
			.sType = VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO,
			.stage = VK_SHADER_STAGE_FRAGMENT_BIT,
			.module = fragment,
			.pName = "main",
		},
	};
	VkPipelineVertexInputStateCreateInfo input = {.sType = VK_STRUCTURE_TYPE_PIPELINE_VERTEX_INPUT_STATE_CREATE_INFO};
	VkPipelineInputAssemblyStateCreateInfo assembly = {
		.sType = VK_STRUCTURE_TYPE_PIPELINE_INPUT_ASSEMBLY_STATE_CREATE_INFO,
		.topology = VK_PRIMITIVE_TOPOLOGY_TRIANGLE_LIST,
	};
	VkPipelineViewportStateCreateInfo viewport = {
		.sType = VK_STRUCTURE_TYPE_PIPELINE_VIEWPORT_STATE_CREATE_INFO,
		.viewportCount = 1,
		.scissorCount = 1,
	};
	VkPipelineRasterizationStateCreateInfo raster = {
		.sType = VK_STRUCTURE_TYPE_PIPELINE_RASTERIZATION_STATE_CREATE_INFO,
		.polygonMode = VK_POLYGON_MODE_FILL,
		.cullMode = VK_CULL_MODE_NONE,
		.frontFace = VK_FRONT_FACE_CLOCKWISE,
		.lineWidth = 1.0f,
	};
	VkPipelineMultisampleStateCreateInfo multisample = {
		.sType = VK_STRUCTURE_TYPE_PIPELINE_MULTISAMPLE_STATE_CREATE_INFO,
		.rasterizationSamples = VK_SAMPLE_COUNT_1_BIT,
	};
	VkPipelineColorBlendAttachmentState blend = {
		.colorWriteMask = VK_COLOR_COMPONENT_R_BIT | VK_COLOR_COMPONENT_G_BIT | VK_COLOR_COMPONENT_B_BIT |
			VK_COLOR_COMPONENT_A_BIT,
	};
	VkPipelineColorBlendStateCreateInfo blending = {
		.sType = VK_STRUCTURE_TYPE_PIPELINE_COLOR_BLEND_STATE_CREATE_INFO,
		.attachmentCount = 1,
		.pAttachments = &blend,
	};
	VkDynamicState dynamic[] = {VK_DYNAMIC_STATE_VIEWPORT, VK_DYNAMIC_STATE_SCISSOR};
	VkPipelineDynamicStateCreateInfo dynamics = {
		.sType = VK_STRUCTURE_TYPE_PIPELINE_DYNAMIC_STATE_CREATE_INFO,
		.dynamicStateCount = 2,
		.pDynamicStates = dynamic,
	};
	VkGraphicsPipelineCreateInfo info = {
		.sType = VK_STRUCTURE_TYPE_GRAPHICS_PIPELINE_CREATE_INFO,
		.stageCount = 2,
		.pStages = stages,
		.pVertexInputState = &input,
		.pInputAssemblyState = &assembly,
		.pViewportState = &viewport,
		.pRasterizationState = &raster,
		.pMultisampleState = &multisample,
		.pColorBlendState = &blending,
		.pDynamicState = &dynamics,
		.layout = r->layout,
		.renderPass = r->pass,
	};
	check("vkCreateGraphicsPipelines", vkCreateGraphicsPipelines(r->device, VK_NULL_HANDLE, 1, &info, NULL, &r->pipeline));
	vkDestroyShaderModule(r->device, vertex, NULL);
	vkDestroyShaderModule(r->device, fragment, NULL);
}

static void create_frame_objects(struct renderer *r) {
	VkCommandPoolCreateInfo pool = {
		.sType = VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO,
		.flags = VK_COMMAND_POOL_CREATE_RESET_COMMAND_BUFFER_BIT,
		.queueFamilyIndex = r->family,
	};
	check("vkCreateCommandPool", vkCreateCommandPool(r->device, &pool, NULL, &r->pool));
	VkCommandBufferAllocateInfo allocate = {
		.sType = VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO,
		.commandPool = r->pool,
		.level = VK_COMMAND_BUFFER_LEVEL_PRIMARY,
		.commandBufferCount = 1,
	};
	check("vkAllocateCommandBuffers", vkAllocateCommandBuffers(r->device, &allocate, &r->commands));
	VkSemaphoreCreateInfo semaphore = {.sType = VK_STRUCTURE_TYPE_SEMAPHORE_CREATE_INFO};
	check("vkCreateSemaphore", vkCreateSemaphore(r->device, &semaphore, NULL, &r->acquired));
	VkFenceCreateInfo fence = {.sType = VK_STRUCTURE_TYPE_FENCE_CREATE_INFO, .flags = VK_FENCE_CREATE_SIGNALED_BIT};
	check("vkCreateFence", vkCreateFence(r->device, &fence, NULL, &r->done));
}

static void destroy_swapchain(struct renderer *r) {
	struct swapchain *c = &r->chain;
	for (uint32_t i = 0; i < c->count; i++) {
		vkDestroyFramebuffer(r->device, c->framebuffers[i], NULL);
		vkDestroyImageView(r->device, c->views[i], NULL);
		vkDestroySemaphore(r->device, c->rendered[i], NULL);
	}
	c->count = 0;
}

static VkExtent2D surface_extent(const VkSurfaceCapabilitiesKHR *caps, const struct window *w) {
	if (caps->currentExtent.width != UINT32_MAX)
		return caps->currentExtent;
	VkExtent2D extent = {w->width, w->height};
	if (extent.width < caps->minImageExtent.width)
		extent.width = caps->minImageExtent.width;
	if (extent.height < caps->minImageExtent.height)
		extent.height = caps->minImageExtent.height;
	if (extent.width > caps->maxImageExtent.width)
		extent.width = caps->maxImageExtent.width;
	if (extent.height > caps->maxImageExtent.height)
		extent.height = caps->maxImageExtent.height;
	return extent;
}

static void create_swapchain(struct renderer *r, const struct window *w) {
	VkSurfaceCapabilitiesKHR caps;
	check("vkGetPhysicalDeviceSurfaceCapabilitiesKHR",
		vkGetPhysicalDeviceSurfaceCapabilitiesKHR(r->gpu, r->surface, &caps));
	uint32_t wanted = caps.minImageCount + 1;
	if (caps.maxImageCount != 0 && wanted > caps.maxImageCount)
		wanted = caps.maxImageCount;
	if (wanted > MAX_IMAGES)
		wanted = MAX_IMAGES;
	VkSwapchainKHR old = r->chain.handle;
	r->chain.extent = surface_extent(&caps, w);
	VkSwapchainCreateInfoKHR info = {
		.sType = VK_STRUCTURE_TYPE_SWAPCHAIN_CREATE_INFO_KHR,
		.surface = r->surface,
		.minImageCount = wanted,
		.imageFormat = r->format.format,
		.imageColorSpace = r->format.colorSpace,
		.imageExtent = r->chain.extent,
		.imageArrayLayers = 1,
		.imageUsage = VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT,
		.imageSharingMode = VK_SHARING_MODE_EXCLUSIVE,
		.preTransform = caps.currentTransform,
		.compositeAlpha = VK_COMPOSITE_ALPHA_OPAQUE_BIT_KHR,
		.presentMode = VK_PRESENT_MODE_FIFO_KHR,
		.clipped = VK_TRUE,
		.oldSwapchain = old,
	};
	check("vkCreateSwapchainKHR", vkCreateSwapchainKHR(r->device, &info, NULL, &r->chain.handle));
	if (old != VK_NULL_HANDLE)
		vkDestroySwapchainKHR(r->device, old, NULL);
	VkImage images[MAX_IMAGES];
	uint32_t count = MAX_IMAGES;
	VkResult listed = vkGetSwapchainImagesKHR(r->device, r->chain.handle, &count, images);
	if (listed != VK_SUCCESS && listed != VK_INCOMPLETE)
		fail("vkGetSwapchainImagesKHR", listed);
	VkSemaphoreCreateInfo semaphore = {.sType = VK_STRUCTURE_TYPE_SEMAPHORE_CREATE_INFO};
	for (uint32_t i = 0; i < count; i++) {
		VkImageViewCreateInfo view = {
			.sType = VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO,
			.image = images[i],
			.viewType = VK_IMAGE_VIEW_TYPE_2D,
			.format = r->format.format,
			.subresourceRange = {.aspectMask = VK_IMAGE_ASPECT_COLOR_BIT, .levelCount = 1, .layerCount = 1},
		};
		check("vkCreateImageView", vkCreateImageView(r->device, &view, NULL, &r->chain.views[i]));
		VkFramebufferCreateInfo framebuffer = {
			.sType = VK_STRUCTURE_TYPE_FRAMEBUFFER_CREATE_INFO,
			.renderPass = r->pass,
			.attachmentCount = 1,
			.pAttachments = &r->chain.views[i],
			.width = r->chain.extent.width,
			.height = r->chain.extent.height,
			.layers = 1,
		};
		check("vkCreateFramebuffer", vkCreateFramebuffer(r->device, &framebuffer, NULL, &r->chain.framebuffers[i]));
		check("vkCreateSemaphore", vkCreateSemaphore(r->device, &semaphore, NULL, &r->chain.rendered[i]));
	}
	r->chain.count = count;
}

static void rebuild_swapchain(struct renderer *r, const struct window *w) {
	vkDeviceWaitIdle(r->device);
	destroy_swapchain(r);
	create_swapchain(r, w);
}

static void record(struct renderer *r, uint32_t image, float angle) {
	VkExtent2D extent = r->chain.extent;
	VkCommandBufferBeginInfo begin = {
		.sType = VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO,
		.flags = VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT,
	};
	check("vkResetCommandBuffer", vkResetCommandBuffer(r->commands, 0));
	check("vkBeginCommandBuffer", vkBeginCommandBuffer(r->commands, &begin));
	VkClearValue clear = {.color = {.float32 = {0.07f, 0.08f, 0.10f, 1.0f}}};
	VkRenderPassBeginInfo pass = {
		.sType = VK_STRUCTURE_TYPE_RENDER_PASS_BEGIN_INFO,
		.renderPass = r->pass,
		.framebuffer = r->chain.framebuffers[image],
		.renderArea = {.extent = extent},
		.clearValueCount = 1,
		.pClearValues = &clear,
	};
	vkCmdBeginRenderPass(r->commands, &pass, VK_SUBPASS_CONTENTS_INLINE);
	vkCmdBindPipeline(r->commands, VK_PIPELINE_BIND_POINT_GRAPHICS, r->pipeline);
	VkViewport viewport = {.width = (float)extent.width, .height = (float)extent.height, .maxDepth = 1.0f};
	VkRect2D scissor = {.extent = extent};
	vkCmdSetViewport(r->commands, 0, 1, &viewport);
	vkCmdSetScissor(r->commands, 0, 1, &scissor);
	struct push push = {.angle = angle, .aspect = (float)extent.width / (float)extent.height};
	vkCmdPushConstants(r->commands, r->layout, VK_SHADER_STAGE_VERTEX_BIT, 0, sizeof push, &push);
	vkCmdDraw(r->commands, 3, 1, 0, 0);
	vkCmdEndRenderPass(r->commands);
	check("vkEndCommandBuffer", vkEndCommandBuffer(r->commands));
}

static bool out_of_date(VkResult result) {
	return result == VK_ERROR_OUT_OF_DATE_KHR || result == VK_SUBOPTIMAL_KHR;
}

static bool draw(struct renderer *r, float angle) {
	check("vkWaitForFences", vkWaitForFences(r->device, 1, &r->done, VK_TRUE, UINT64_MAX));
	uint32_t image;
	VkResult acquired = vkAcquireNextImageKHR(r->device, r->chain.handle, UINT64_MAX, r->acquired, VK_NULL_HANDLE, &image);
	if (acquired == VK_ERROR_OUT_OF_DATE_KHR)
		return false;
	if (acquired != VK_SUCCESS && acquired != VK_SUBOPTIMAL_KHR)
		fail("vkAcquireNextImageKHR", acquired);
	check("vkResetFences", vkResetFences(r->device, 1, &r->done));
	record(r, image, angle);
	VkPipelineStageFlags wait = VK_PIPELINE_STAGE_COLOR_ATTACHMENT_OUTPUT_BIT;
	VkSubmitInfo submit = {
		.sType = VK_STRUCTURE_TYPE_SUBMIT_INFO,
		.waitSemaphoreCount = 1,
		.pWaitSemaphores = &r->acquired,
		.pWaitDstStageMask = &wait,
		.commandBufferCount = 1,
		.pCommandBuffers = &r->commands,
		.signalSemaphoreCount = 1,
		.pSignalSemaphores = &r->chain.rendered[image],
	};
	check("vkQueueSubmit", vkQueueSubmit(r->queue, 1, &submit, r->done));
	VkPresentInfoKHR present = {
		.sType = VK_STRUCTURE_TYPE_PRESENT_INFO_KHR,
		.waitSemaphoreCount = 1,
		.pWaitSemaphores = &r->chain.rendered[image],
		.swapchainCount = 1,
		.pSwapchains = &r->chain.handle,
		.pImageIndices = &image,
	};
	VkResult presented = vkQueuePresentKHR(r->queue, &present);
	if (out_of_date(presented) || out_of_date(acquired))
		return false;
	if (presented != VK_SUCCESS)
		fail("vkQueuePresentKHR", presented);
	return true;
}

static void destroy(struct renderer *r) {
	vkDeviceWaitIdle(r->device);
	destroy_swapchain(r);
	vkDestroySwapchainKHR(r->device, r->chain.handle, NULL);
	vkDestroyFence(r->device, r->done, NULL);
	vkDestroySemaphore(r->device, r->acquired, NULL);
	vkDestroyCommandPool(r->device, r->pool, NULL);
	vkDestroyPipeline(r->device, r->pipeline, NULL);
	vkDestroyPipelineLayout(r->device, r->layout, NULL);
	vkDestroyRenderPass(r->device, r->pass, NULL);
	vkDestroyDevice(r->device, NULL);
	vkDestroySurfaceKHR(r->instance, r->surface, NULL);
	vkDestroyInstance(r->instance, NULL);
}

static double seconds(void) {
	struct timespec now;
	clock_gettime(CLOCK_MONOTONIC, &now);
	return (double)now.tv_sec + (double)now.tv_nsec / 1e9;
}

static unsigned long frame_limit(int argc, char **argv) {
	if (argc == 3 && strcmp(argv[1], "--frames") == 0)
		return strtoul(argv[2], NULL, 10);
	if (argc != 1) {
		fprintf(stderr, "usage: hello-vulkan [--frames count]\n");
		exit(2);
	}
	return 0;
}

int main(int argc, char **argv) {
	unsigned long limit = frame_limit(argc, argv);
	openlog("hello-vulkan", LOG_PERROR, LOG_USER);
	struct window w;
	struct renderer r = {0};
	open_window(&w);
	create_instance(&r, &w);
	choose_gpu(&r);
	create_device(&r);
	choose_format(&r);
	create_render_pass(&r);
	create_pipeline(&r);
	create_frame_objects(&r);
	create_swapchain(&r, &w);
	double start = seconds();
	double last_report = start;
	unsigned long frames = 0;
	unsigned long reported = 0;
	while (!w.closed && (limit == 0 || frames < limit)) {
		if (wl_display_dispatch_pending(w.display) == -1)
			break;
		if (w.resized) {
			w.resized = false;
			rebuild_swapchain(&r, &w);
		}
		double now = seconds();
		float angle = (float)((now - start) * TURNS_PER_SECOND * 2.0 * M_PI);
		if (!draw(&r, angle)) {
			rebuild_swapchain(&r, &w);
			continue;
		}
		frames++;
		if (now - last_report >= REPORT_SECONDS) {
			double rate = (double)(frames - reported) / (now - last_report);
			last_report = now;
			reported = frames;
			syslog(LOG_INFO, "%lu frames, %.1f per second", frames, rate);
		}
	}
	destroy(&r);
	syslog(LOG_INFO, "done after %lu frames", frames);
	wl_display_disconnect(w.display);
	return 0;
}
