#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <stdarg.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/socket.h>
#include <sys/un.h>
#include <unistd.h>

enum {
	DISPLAY = 1,
	REGISTRY = 2,
	SYNC_DONE = 3,
	COMPOSITOR = 4,
	SHM = 5,
	WM_BASE = 6,
	SURFACE = 7,
	XDG_SURFACE = 8,
	TOPLEVEL = 9,
	POOL = 10,
	BUFFER = 11,
	FRAME = 12,
	BAD_SYNC = 13,
	SEAT = 14,
	KEYBOARD = 15,
	POINTER = 16,
	DECORATION_MANAGER = 17,
	DECORATION = 18,
	CURSOR_SHAPES = 19,
	CURSOR_SHAPE = 20,
	SUBCOMPOSITOR = 21,
	CHILD = 22,
	SUBSURFACE = 23,
	CHILD_BUFFER = 24,
	POSITIONER = 25,
	MENU = 26,
	MENU_XDG = 27,
	POPUP = 28,
	MENU_BUFFER = 29,
	DATA_MANAGER = 30,
	SOURCE = 31,
	DEVICE = 32,
	SECOND_DEVICE = 33,
	SECOND_FRAME = 34,
	OUTPUT = 35,
};

enum { WIDTH = 200, HEIGHT = 120, CHILD_SIZE = 40, MENU_WIDTH = 80, MENU_HEIGHT = 40 };
enum { MAX_STATES = 8 };

static const char clipboard_text[] = "from wayland";

struct globals {
	uint32_t compositor, shm, wm_base, seat, subcompositor, data_manager, decorations, cursor_shapes, output;
};

struct seen {
	uint32_t configure_width, configure_height, states[MAX_STATES], state_count;
	uint32_t decoration_mode;
	int keyboard_entered;
	int send_fd;
	uint32_t offer, selection;
	int32_t popup_x, popup_y;
	uint32_t screen_width, screen_height;
};

static int sock;
static uint32_t out[1024];
static size_t used;
static struct seen seen = {.send_fd = -1};
static FILE *report;

static void say(const char *format, ...)
{
	va_list list;
	va_start(list, format);
	vprintf(format, list);
	va_end(list);
	fflush(stdout);
	if (!report)
		return;
	va_start(list, format);
	vfprintf(report, format, list);
	va_end(list);
	fflush(report);
}

static void begin(uint32_t object, uint16_t opcode)
{
	used = 2;
	out[0] = object;
	out[1] = opcode;
}

static void put(uint32_t value)
{
	out[used++] = value;
}

static void put_string(const char *text)
{
	size_t length = strlen(text) + 1;
	put((uint32_t)length);
	memset(&out[used], 0, (length + 3) & ~3u);
	memcpy(&out[used], text, length);
	used += (length + 3) / 4;
}

static int send_message(int fd)
{
	out[1] |= (uint32_t)(used * 4) << 16;
	char control[CMSG_SPACE(sizeof(int))];
	struct iovec iov = {.iov_base = out, .iov_len = used * 4};
	struct msghdr message = {.msg_iov = &iov, .msg_iovlen = 1};
	if (fd >= 0) {
		message.msg_control = control;
		message.msg_controllen = sizeof(control);
		struct cmsghdr *c = CMSG_FIRSTHDR(&message);
		c->cmsg_len = CMSG_LEN(sizeof(int));
		c->cmsg_level = SOL_SOCKET;
		c->cmsg_type = SCM_RIGHTS;
		memcpy(CMSG_DATA(c), &fd, sizeof(int));
	}
	return sendmsg(sock, &message, MSG_NOSIGNAL) == (ssize_t)(used * 4) ? 0 : -1;
}

static void send_request(uint32_t object, uint16_t opcode)
{
	begin(object, opcode);
	send_message(-1);
}

static uint8_t in[8192];
static size_t filled;
static int fds[16];
static size_t fd_count;

static void receive_some(void)
{
	char control[CMSG_SPACE(sizeof(int) * 4)];
	struct iovec iov = {.iov_base = in + filled, .iov_len = sizeof(in) - filled};
	struct msghdr message = {.msg_iov = &iov, .msg_iovlen = 1, .msg_control = control,
	                         .msg_controllen = sizeof(control)};
	ssize_t n = recvmsg(sock, &message, 0);
	if (n <= 0) {
		filled = sizeof(in) + 1;
		return;
	}
	filled += (size_t)n;
	for (struct cmsghdr *c = CMSG_FIRSTHDR(&message); c; c = CMSG_NXTHDR(&message, c)) {
		if (c->cmsg_level != SOL_SOCKET || c->cmsg_type != SCM_RIGHTS)
			continue;
		size_t count = (c->cmsg_len - CMSG_LEN(0)) / sizeof(int);
		for (size_t i = 0; i < count && fd_count < 16; i++)
			memcpy(&fds[fd_count++], CMSG_DATA(c) + i * sizeof(int), sizeof(int));
	}
}

static int take_fd(void)
{
	if (fd_count == 0)
		return -1;
	int fd = fds[0];
	memmove(fds, fds + 1, (--fd_count) * sizeof(int));
	return fd;
}

static int next_event(uint32_t *object, uint16_t *opcode, uint32_t **args, size_t *words)
{
	static size_t consumed;
	if (consumed) {
		memmove(in, in + consumed, filled - consumed);
		filled -= consumed;
		consumed = 0;
	}
	while (filled < 8 || filled < (((uint32_t *)in)[1] >> 16)) {
		receive_some();
		if (filled > sizeof(in))
			return -1;
	}
	uint32_t *header = (uint32_t *)in;
	size_t size = header[1] >> 16;
	*object = header[0];
	*opcode = header[1] & 0xffff;
	*args = header + 2;
	*words = (size - 8) / 4;
	consumed = size;
	return 0;
}

static int fail(const char *what)
{
	say("hxwayland-test: FAIL %s (%s)\n", what, strerror(errno));
	return 1;
}

static void bind_global(uint32_t name, const char *interface, uint32_t version, uint32_t id)
{
	begin(REGISTRY, 0);
	put(name);
	put_string(interface);
	put(version);
	put(id);
	send_message(-1);
}

static int connect_display(void)
{
	const char *runtime = getenv("XDG_RUNTIME_DIR");
	const char *display = getenv("WAYLAND_DISPLAY");
	struct sockaddr_un address = {.sun_family = AF_UNIX};
	snprintf(address.sun_path, sizeof(address.sun_path), "%s/%s", runtime ? runtime : "/tmp",
	         display ? display : "wayland-0");
	sock = socket(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0);
	return sock >= 0 && connect(sock, (struct sockaddr *)&address, sizeof(address)) == 0 ? 0 : -1;
}

static void note_global(struct globals *g, uint32_t name, const char *interface)
{
	static const struct {
		const char *text;
		size_t offset;
	} known[] = {
	    {"wl_compositor", offsetof(struct globals, compositor)},
	    {"wl_shm", offsetof(struct globals, shm)},
	    {"xdg_wm_base", offsetof(struct globals, wm_base)},
	    {"wl_seat", offsetof(struct globals, seat)},
	    {"wl_output", offsetof(struct globals, output)},
	    {"wl_subcompositor", offsetof(struct globals, subcompositor)},
	    {"wl_data_device_manager", offsetof(struct globals, data_manager)},
	    {"zxdg_decoration_manager_v1", offsetof(struct globals, decorations)},
	    {"wp_cursor_shape_manager_v1", offsetof(struct globals, cursor_shapes)},
	};
	for (size_t i = 0; i < sizeof(known) / sizeof(known[0]); i++)
		if (strcmp(interface, known[i].text) == 0)
			memcpy((char *)g + known[i].offset, &name, sizeof(name));
}

static int read_globals(struct globals *g)
{
	begin(DISPLAY, 1);
	put(REGISTRY);
	send_message(-1);
	begin(DISPLAY, 0);
	put(SYNC_DONE);
	send_message(-1);
	for (;;) {
		uint32_t object, *args;
		uint16_t opcode;
		size_t words;
		if (next_event(&object, &opcode, &args, &words) < 0)
			return -1;
		if (object == SYNC_DONE)
			return g->compositor && g->shm && g->wm_base && g->seat && g->subcompositor && g->data_manager &&
			               g->decorations && g->cursor_shapes
			           ? 0
			           : -1;
		if (object == REGISTRY && opcode == 0)
			note_global(g, args[0], (const char *)&args[2]);
	}
}

static void record(uint32_t object, uint16_t opcode, uint32_t *args)
{
	if (object == TOPLEVEL && opcode == 0) {
		seen.configure_width = args[0];
		seen.configure_height = args[1];
		seen.state_count = args[2] / 4 < MAX_STATES ? args[2] / 4 : MAX_STATES;
		memcpy(seen.states, &args[3], seen.state_count * 4);
	} else if (object == DECORATION && opcode == 0) {
		seen.decoration_mode = args[0];
	} else if (object == KEYBOARD && opcode == 0) {
		int keymap = take_fd();
		if (keymap >= 0)
			close(keymap);
	} else if (object == KEYBOARD && opcode == 1) {
		seen.keyboard_entered = 1;
	} else if (object == SOURCE && opcode == 1) {
		seen.send_fd = take_fd();
	} else if ((object == DEVICE || object == SECOND_DEVICE) && opcode == 0) {
		seen.offer = args[0];
	} else if ((object == DEVICE || object == SECOND_DEVICE) && opcode == 5) {
		seen.selection = args[0];
	} else if (object == POPUP && opcode == 0) {
		seen.popup_x = (int32_t)args[0];
		seen.popup_y = (int32_t)args[1];
	} else if (object == OUTPUT && opcode == 1) {
		seen.screen_width = args[1];
		seen.screen_height = args[2];
	}
}

static int wait_for(uint32_t wanted_object, uint16_t wanted_opcode, uint32_t *first)
{
	for (;;) {
		uint32_t object, *args;
		uint16_t opcode;
		size_t words;
		if (next_event(&object, &opcode, &args, &words) < 0)
			return -1;
		if (object == DISPLAY && opcode == 0) {
			say("hxwayland-test: display error %u on %u: %s\n", args[1], args[0], (const char *)&args[3]);
			if (wanted_object == DISPLAY)
				return 0;
			return -1;
		}
		record(object, opcode, args);
		if (object == wanted_object && opcode == wanted_opcode) {
			if (first && words)
				*first = args[0];
			return 0;
		}
	}
}

static int has_state(uint32_t state)
{
	for (uint32_t i = 0; i < seen.state_count; i++)
		if (seen.states[i] == state)
			return 1;
	return 0;
}

static int ack_next_configure(uint32_t xdg)
{
	uint32_t serial = 0;
	if (wait_for(xdg, 0, &serial) < 0)
		return -1;
	begin(xdg, 4);
	put(serial);
	return send_message(-1);
}

static void attach_and_commit(uint32_t surface, uint32_t buffer, uint32_t frame)
{
	begin(surface, 1);
	put(buffer);
	put(0);
	put(0);
	send_message(-1);
	if (frame) {
		begin(surface, 3);
		put(frame);
		send_message(-1);
	}
	send_request(surface, 6);
}

static void make_buffer(uint32_t id, uint32_t offset, uint32_t width, uint32_t height)
{
	begin(POOL, 0);
	put(id);
	put(offset);
	put(width);
	put(height);
	put(width * 4);
	put(1);
	send_message(-1);
}

static int check_decorations(void)
{
	if (seen.decoration_mode != 2)
		return fail("server side decorations");
	say("hxwayland-test: decorations server side\n");
	return 0;
}

static int configure_until(int state, int wanted)
{
	for (int tries = 0; tries < 8; tries++) {
		if (ack_next_configure(XDG_SURFACE) < 0)
			return -1;
		if (has_state(state) == wanted)
			return 0;
	}
	return -1;
}

static int check_maximize(void)
{
	send_request(TOPLEVEL, 9);
	if (configure_until(1, 1) < 0 || seen.configure_width <= WIDTH)
		return fail("maximize");
	say("hxwayland-test: maximized to %ux%u\n", seen.configure_width, seen.configure_height);
	send_request(TOPLEVEL, 10);
	if (configure_until(1, 0) < 0)
		return fail("restore");
	say("hxwayland-test: restored to %ux%u\n", seen.configure_width, seen.configure_height);
	return 0;
}

static int check_full_screen(void)
{
	begin(TOPLEVEL, 11);
	put(0);
	send_message(-1);
	if (configure_until(2, 1) < 0 || seen.configure_width <= WIDTH)
		return fail("full screen");
	say("hxwayland-test: full screen at %ux%u\n", seen.configure_width, seen.configure_height);
	send_request(TOPLEVEL, 12);
	if (configure_until(2, 0) < 0)
		return fail("leave full screen");
	say("hxwayland-test: left full screen at %ux%u\n", seen.configure_width, seen.configure_height);
	return 0;
}

static int check_popup(void)
{
	begin(WM_BASE, 1);
	put(POSITIONER);
	send_message(-1);
	begin(POSITIONER, 1);
	put(MENU_WIDTH);
	put(MENU_HEIGHT);
	send_message(-1);
	begin(POSITIONER, 2);
	put(10);
	put(10);
	put(1);
	put(1);
	send_message(-1);
	begin(POSITIONER, 3);
	put(8);
	send_message(-1);
	begin(POSITIONER, 4);
	put(8);
	send_message(-1);
	begin(COMPOSITOR, 0);
	put(MENU);
	send_message(-1);
	begin(WM_BASE, 2);
	put(MENU_XDG);
	put(MENU);
	send_message(-1);
	begin(MENU_XDG, 2);
	put(POPUP);
	put(XDG_SURFACE);
	put(POSITIONER);
	send_message(-1);
	send_request(MENU, 6);
	if (ack_next_configure(MENU_XDG) < 0 || seen.popup_x != 11 || seen.popup_y != 11)
		return fail("popup placement");
	make_buffer(MENU_BUFFER, 0, MENU_WIDTH, MENU_HEIGHT);
	attach_and_commit(MENU, MENU_BUFFER, 0);
	say("hxwayland-test: popup at %d,%d\n", seen.popup_x, seen.popup_y);
	send_request(POPUP, 0);
	send_request(MENU_XDG, 0);
	send_request(POSITIONER, 0);
	return 0;
}

static int write_selection(void)
{
	begin(DATA_MANAGER, 0);
	put(SOURCE);
	send_message(-1);
	begin(SOURCE, 0);
	put_string("text/plain;charset=utf-8");
	send_message(-1);
	begin(DATA_MANAGER, 1);
	put(DEVICE);
	put(SEAT);
	send_message(-1);
	begin(DEVICE, 1);
	put(SOURCE);
	put(0);
	send_message(-1);
	if (wait_for(SOURCE, 1, NULL) < 0 || seen.send_fd < 0)
		return fail("clipboard send");
	if (write(seen.send_fd, clipboard_text, strlen(clipboard_text)) != (ssize_t)strlen(clipboard_text))
		return fail("clipboard write");
	close(seen.send_fd);
	usleep(300000);
	send_request(SOURCE, 1);
	send_request(DEVICE, 2);
	return 0;
}

static int read_selection(void)
{
	seen.offer = seen.selection = 0;
	begin(DATA_MANAGER, 1);
	put(SECOND_DEVICE);
	put(SEAT);
	send_message(-1);
	if (wait_for(SECOND_DEVICE, 5, NULL) < 0 || seen.selection == 0 || seen.selection != seen.offer)
		return fail("clipboard offer");
	int pipe_ends[2];
	if (pipe(pipe_ends) < 0)
		return fail("pipe");
	begin(seen.offer, 1);
	put_string("text/plain;charset=utf-8");
	if (send_message(pipe_ends[1]) < 0)
		return fail("clipboard receive");
	close(pipe_ends[1]);
	char text[64] = {0};
	size_t have = 0;
	ssize_t n;
	while (have < sizeof(text) - 1 && (n = read(pipe_ends[0], text + have, sizeof(text) - 1 - have)) > 0)
		have += (size_t)n;
	close(pipe_ends[0]);
	if (strcmp(text, clipboard_text) != 0)
		return fail("clipboard text");
	say("hxwayland-test: clipboard round trip\n");
	return 0;
}

static int show_main_window(void)
{
	begin(COMPOSITOR, 0);
	put(SURFACE);
	send_message(-1);
	begin(WM_BASE, 2);
	put(XDG_SURFACE);
	put(SURFACE);
	send_message(-1);
	begin(XDG_SURFACE, 1);
	put(TOPLEVEL);
	send_message(-1);
	begin(TOPLEVEL, 2);
	put_string("hello");
	send_message(-1);
	begin(DECORATION_MANAGER, 1);
	put(DECORATION);
	put(TOPLEVEL);
	send_message(-1);
	send_request(SURFACE, 6);
	if (wait_for(DECORATION, 0, NULL) < 0 || ack_next_configure(XDG_SURFACE) < 0)
		return fail("configure");
	if (check_decorations())
		return 1;

	size_t size = WIDTH * HEIGHT * 4 + CHILD_SIZE * CHILD_SIZE * 4;
	int memory = memfd_create("hxwayland-test", MFD_CLOEXEC);
	if (memory < 0 || ftruncate(memory, (off_t)size) < 0)
		return fail("memfd");
	uint32_t *pixels = mmap(NULL, size, PROT_READ | PROT_WRITE, MAP_SHARED, memory, 0);
	if (pixels == MAP_FAILED)
		return fail("mmap");
	for (size_t i = 0; i < WIDTH * HEIGHT; i++)
		pixels[i] = 0xff3060a0;
	for (size_t i = 0; i < CHILD_SIZE * CHILD_SIZE; i++)
		pixels[WIDTH * HEIGHT + i] = 0xffe0a030;
	begin(SHM, 0);
	put(POOL);
	put((uint32_t)size);
	if (send_message(memory) < 0)
		return fail("create_pool");
	make_buffer(BUFFER, 0, WIDTH, HEIGHT);
	make_buffer(CHILD_BUFFER, WIDTH * HEIGHT * 4, CHILD_SIZE, CHILD_SIZE);

	begin(COMPOSITOR, 0);
	put(CHILD);
	send_message(-1);
	begin(SUBCOMPOSITOR, 1);
	put(SUBSURFACE);
	put(CHILD);
	put(SURFACE);
	send_message(-1);
	begin(SUBSURFACE, 1);
	put(20);
	put(20);
	send_message(-1);
	attach_and_commit(CHILD, CHILD_BUFFER, 0);
	attach_and_commit(SURFACE, BUFFER, FRAME);
	if (wait_for(FRAME, 0, NULL) < 0)
		return fail("frame");
	if (ftruncate(memory, 0) == 0)
		return fail("the pool still can shrink");
	say("hxwayland-test: frame shown\n");
	return 0;
}

static void bind_input(const struct globals *g)
{
	bind_global(g->seat, "wl_seat", 5, SEAT);
	begin(SEAT, 0);
	put(POINTER);
	send_message(-1);
	begin(SEAT, 1);
	put(KEYBOARD);
	send_message(-1);
	begin(CURSOR_SHAPES, 1);
	put(CURSOR_SHAPE);
	put(POINTER);
	send_message(-1);
	begin(CURSOR_SHAPE, 1);
	put(0);
	put(4);
	send_message(-1);
}

static int watch_screen(const struct globals *g)
{
	bind_global(g->output, "wl_output", 2, OUTPUT);
	for (int times = 0; times < 2; times++) {
		if (wait_for(OUTPUT, 2, NULL) < 0)
			return fail("wl_output");
		say("hxwayland-test: the screen is %ux%u\n", seen.screen_width, seen.screen_height);
	}
	return 0;
}

int main(int argc, char **argv)
{
	struct globals g = {0};
	report = fopen("/tmp/hxwayland-test.log", "w");
	if (connect_display() < 0)
		return fail("connect");
	if (read_globals(&g) < 0)
		return fail("registry");
	bind_global(g.compositor, "wl_compositor", 4, COMPOSITOR);
	bind_global(g.shm, "wl_shm", 1, SHM);
	bind_global(g.wm_base, "xdg_wm_base", 3, WM_BASE);
	bind_global(g.subcompositor, "wl_subcompositor", 1, SUBCOMPOSITOR);
	bind_global(g.data_manager, "wl_data_device_manager", 3, DATA_MANAGER);
	bind_global(g.decorations, "zxdg_decoration_manager_v1", 1, DECORATION_MANAGER);
	bind_global(g.cursor_shapes, "wp_cursor_shape_manager_v1", 1, CURSOR_SHAPES);
	bind_input(&g);
	if (show_main_window())
		return 1;
	if (argc > 1 && strcmp(argv[1], "screen") == 0)
		return watch_screen(&g);
	if (!seen.keyboard_entered && wait_for(KEYBOARD, 1, NULL) < 0)
		return fail("keyboard focus");
	if (write_selection() || read_selection() || check_popup() || check_maximize() || check_full_screen())
		return 1;
	begin(SURFACE, 3);
	put(SECOND_FRAME);
	send_message(-1);
	attach_and_commit(SURFACE, BUFFER, 0);
	if (wait_for(SECOND_FRAME, 0, NULL) < 0)
		return fail("second frame");
	send_request(BUFFER, 99);
	if (wait_for(DISPLAY, 0, NULL) < 0)
		return fail("protocol error report");
	say("hxwayland-test: PASS\n");
	return 0;
}
