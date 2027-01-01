// SPDX-License-Identifier: GPL-2.0-or-later
#include <linux/bug.h>
#include <linux/completion.h>
#include <linux/delay.h>
#include <linux/dma-mapping.h>
#include <linux/interrupt.h>
#include <linux/list.h>
#include <linux/module.h>
#include <linux/mutex.h>
#include <linux/pci.h>
#include <linux/string.h>
#include <linux/workqueue.h>

#define QUEUE_ENTRIES 16
#define QUEUE_BYTES 4096
#define AVAILABLE_AT 1024
#define USED_AT 2048
#define NO_VECTOR 0xffff
#define DESCRIPTOR_NEXT 1
#define DESCRIPTOR_WRITE 2
#define STATUS_ACKNOWLEDGE 1
#define STATUS_DRIVER 2
#define STATUS_READY 4
#define STATUS_FEATURES 8
#define VERSION_1_WORD 1
#define VERSION_1_BIT 1
#define GET_DISPLAY_INFO 0x100
#define OK_DISPLAY_INFO 0x1101
#define DISPLAYS 16
#define ANSWER_MS 2000

struct region {
	u8 capability, next, length, type;
	u8 bar, id, padding[2];
	u32 offset, size;
};

struct common {
	u32 device_feature_select, device_feature;
	u32 driver_feature_select, driver_feature;
	u16 config_vector, queues;
	u8 status, generation;
	u16 queue_select, queue_size, queue_vector, queue_enable, queue_notify_off;
	u64 queue_descriptors, queue_available, queue_used;
} __packed;

struct descriptor {
	u64 address;
	u32 length;
	u16 flags, next;
};

struct available {
	u16 flags, index, ring[QUEUE_ENTRIES];
};

struct used {
	u16 flags, index;
	struct {
		u32 id, length;
	} ring[QUEUE_ENTRIES];
};

struct header {
	u32 type, flags;
	u64 fence;
	u32 context, padding;
};

struct display_info {
	struct header header;
	struct {
		u32 x, y, width, height, enabled, flags;
	} display[DISPLAYS];
};

struct card {
	struct pci_dev *pdev;
	struct common __iomem *common;
	void __iomem *notify;
	u32 notify_step;
	void *queue;
	dma_addr_t queue_bus;
	struct display_info *info;
	dma_addr_t info_bus;
	struct completion answered;
	struct work_struct answer;
	spinlock_t lock;
	unsigned int interrupts;
};

static struct card *bound;

static void answer_work(struct work_struct *work)
{
	struct card *card = container_of(work, struct card, answer);
	struct used *used = card->queue + USED_AT;

	dma_rmb();
	if (READ_ONCE(used->index) == 1)
		complete(&card->answered);
}

static irqreturn_t card_interrupt(int irq, void *context)
{
	struct card *card = context;
	unsigned long flags;

	spin_lock_irqsave(&card->lock, flags);
	card->interrupts++;
	spin_unlock_irqrestore(&card->lock, flags);
	schedule_work(&card->answer);
	return IRQ_HANDLED;
}

static void __iomem *map_region(struct pci_dev *pdev, u8 type, u32 *step)
{
	u8 at = pci_find_capability(pdev, PCI_CAP_ID_VNDR);

	for (; at; at = pci_find_next_capability(pdev, at, PCI_CAP_ID_VNDR)) {
		struct region region;
		u32 *words = (u32 *)&region;
		unsigned int i;

		for (i = 0; i < sizeof(region) / sizeof(u32); i++)
			pci_read_config_dword(pdev, at + i * sizeof(u32), &words[i]);
		if (region.type != type)
			continue;
		if (step)
			pci_read_config_dword(pdev, at + sizeof(region), step);
		return pci_iomap_range(pdev, region.bar, region.offset, region.size);
	}
	return NULL;
}

static int open_queue(struct card *card)
{
	struct common __iomem *common = card->common;

	writeb(0, &common->status);
	while (readb(&common->status))
		udelay(10);
	writeb(STATUS_ACKNOWLEDGE | STATUS_DRIVER, &common->status);
	writel(VERSION_1_WORD, &common->driver_feature_select);
	writel(VERSION_1_BIT, &common->driver_feature);
	writeb(STATUS_ACKNOWLEDGE | STATUS_DRIVER | STATUS_FEATURES, &common->status);
	if (!(readb(&common->status) & STATUS_FEATURES))
		return -ENODEV;
	writew(NO_VECTOR, &common->config_vector);
	writew(0, &common->queue_select);
	writew(QUEUE_ENTRIES, &common->queue_size);
	writew(0, &common->queue_vector);
	if (readw(&common->queue_vector) == NO_VECTOR)
		return -EBUSY;
	writeq(card->queue_bus, &common->queue_descriptors);
	writeq(card->queue_bus + AVAILABLE_AT, &common->queue_available);
	writeq(card->queue_bus + USED_AT, &common->queue_used);
	writew(1, &common->queue_enable);
	writeb(STATUS_ACKNOWLEDGE | STATUS_DRIVER | STATUS_FEATURES | STATUS_READY, &common->status);
	return 0;
}

static void card_free(struct card *card)
{
	struct device *dev = &card->pdev->dev;

	if (card->common)
		iounmap(card->common);
	if (card->notify)
		iounmap(card->notify);
	if (card->queue)
		dma_free_coherent(dev, QUEUE_BYTES, card->queue, card->queue_bus);
	if (card->info)
		dma_free_coherent(dev, 2 * sizeof(*card->info), card->info, card->info_bus);
	kfree(card);
}

static int card_probe(struct pci_dev *pdev, const struct pci_device_id *id)
{
	struct card *card = kzalloc(sizeof(*card), GFP_KERNEL);
	int error;

	if (!card)
		return -ENOMEM;
	card->pdev = pdev;
	init_completion(&card->answered);
	spin_lock_init(&card->lock);
	INIT_WORK(&card->answer, answer_work);
	error = pci_enable_device(pdev);
	if (error)
		goto free;
	error = pci_alloc_irq_vectors(pdev, 1, 1, PCI_IRQ_ALL_TYPES);
	if (error < 0)
		goto free;
	error = -ENOMEM;
	card->common = map_region(pdev, 1, NULL);
	card->notify = map_region(pdev, 2, &card->notify_step);
	card->queue = dma_alloc_coherent(&pdev->dev, QUEUE_BYTES, &card->queue_bus, GFP_KERNEL);
	card->info = dma_alloc_coherent(&pdev->dev, 2 * sizeof(*card->info), &card->info_bus, GFP_KERNEL);
	if (!card->common || !card->notify || !card->queue || !card->info)
		goto free;
	error = request_irq(pci_irq_vector(pdev, 0), card_interrupt, 0, "gpu", card);
	if (error)
		goto free;
	error = open_queue(card);
	if (error)
		goto release;
	pci_set_drvdata(pdev, card);
	bound = card;
	dev_info(&pdev->dev, "ready, %s interrupts, registers of %llu KiB\n",
		 pdev->msix_enabled ? "msi-x" : "msi",
		 (unsigned long long)pci_resource_len(pdev, 4) / 1024);
	return 0;

release:
	free_irq(pci_irq_vector(pdev, 0), card);
free:
	card_free(card);
	return error;
}

static void card_remove(struct pci_dev *pdev)
{
	struct card *card = pci_get_drvdata(pdev);

	writeb(0, &card->common->status);
	free_irq(pci_irq_vector(pdev, 0), card);
	cancel_work_sync(&card->answer);
	bound = NULL;
	card_free(card);
}

static int ask_displays(struct card *card)
{
	struct descriptor *descriptors = card->queue;
	struct available *available = card->queue + AVAILABLE_AT;
	struct display_info *question = card->info, *answer = card->info + 1;
	unsigned int i;

	question->header.type = GET_DISPLAY_INFO;
	descriptors[0] = (struct descriptor){ card->info_bus, sizeof(struct header), DESCRIPTOR_NEXT, 1 };
	descriptors[1] = (struct descriptor){ card->info_bus + sizeof(*card->info), sizeof(*answer),
					      DESCRIPTOR_WRITE, 0 };
	available->ring[0] = 0;
	dma_wmb();
	WRITE_ONCE(available->index, 1);
	writew(0, card->notify + readw(&card->common->queue_notify_off) * card->notify_step);
	if (!wait_for_completion_timeout(&card->answered, msecs_to_jiffies(ANSWER_MS)))
		return __LINE__;
	if (answer->header.type != OK_DISPLAY_INFO || !card->interrupts)
		return __LINE__;
	for (i = 0; i < DISPLAYS; i++)
		if (answer->display[i].enabled)
			pr_info("hxlkpi-check: display %u is %ux%u\n", i, answer->display[i].width,
				answer->display[i].height);
	return answer->display[0].enabled ? 0 : __LINE__;
}

#define WORKERS 4
#define ROUNDS 2000

struct racer {
	struct work_struct work;
	struct list_head link;
};

static DEFINE_MUTEX(race_lock);
static LIST_HEAD(finished);
static unsigned int raced;

static void race(struct work_struct *work)
{
	struct racer *racer = container_of(work, struct racer, work);
	int i;

	for (i = 0; i < ROUNDS; i++) {
		mutex_lock(&race_lock);
		WRITE_ONCE(raced, READ_ONCE(raced) + 1);
		mutex_unlock(&race_lock);
	}
	mutex_lock(&race_lock);
	list_add_tail(&racer->link, &finished);
	mutex_unlock(&race_lock);
}

static int check_queues(void)
{
	struct workqueue_struct *queues[WORKERS];
	struct racer *racers = kcalloc(WORKERS, sizeof(*racers), GFP_KERNEL);
	struct racer *racer, *next;
	int i, found = 0;

	if (!racers)
		return __LINE__;
	for (i = 0; i < WORKERS; i++) {
		queues[i] = alloc_ordered_workqueue("race", 0);
		if (!queues[i])
			return __LINE__;
		INIT_WORK(&racers[i].work, race);
		queue_work(queues[i], &racers[i].work);
	}
	for (i = 0; i < WORKERS; i++) {
		flush_work(&racers[i].work);
		destroy_workqueue(queues[i]);
	}
	list_for_each_entry_safe(racer, next, &finished, link) {
		list_del(&racer->link);
		found++;
	}
	kfree(racers);
	return found == WORKERS && list_empty(&finished) && raced == WORKERS * ROUNDS ? 0 : __LINE__;
}

struct late {
	struct delayed_work work;
	struct completion done;
	unsigned long at;
};

static void late_work(struct work_struct *work)
{
	struct late *late = container_of(to_delayed_work(work), struct late, work);

	late->at = jiffies;
	complete(&late->done);
}

static int check_time(void)
{
	static struct late late;
	unsigned long start = jiffies;
	DECLARE_WAIT_QUEUE_HEAD(nobody);

	init_completion(&late.done);
	INIT_DELAYED_WORK(&late.work, late_work);
	schedule_delayed_work(&late.work, msecs_to_jiffies(30));
	if (!wait_for_completion_timeout(&late.done, msecs_to_jiffies(ANSWER_MS)) || late.at - start < 30)
		return __LINE__;
	schedule_delayed_work(&late.work, msecs_to_jiffies(ANSWER_MS));
	if (!cancel_delayed_work_sync(&late.work))
		return __LINE__;
	start = jiffies;
	if (wait_event_timeout(nobody, false, msecs_to_jiffies(20)) || jiffies - start < 20)
		return __LINE__;
	start = jiffies;
	msleep(10);
	return jiffies - start >= 10 ? 0 : __LINE__;
}

static int check_text(void)
{
	char text[64];

	snprintf(text, sizeof(text), "%-4s|%04x|%#llx|%5d|%.2s|%c", "ab", 0x2f, 0x1234567890ull, -42, "xyz", '!');
	if (memcmp(text, "ab  |002f|0x1234567890|  -42|xy|!", 34))
		return __LINE__;
	return scnprintf(text, 4, "%s", "longer") == 3 && !text[3] ? 0 : __LINE__;
}

static int check_memory(void)
{
	u8 *memory = kzalloc(100, GFP_KERNEL);
	int i;

	if (!memory || ksize(memory) < 100)
		return __LINE__;
	for (i = 0; i < 100; i++)
		if (memory[i])
			return __LINE__;
	memory[99] = 7;
	memory = krealloc(memory, 100000, GFP_KERNEL);
	if (!memory || memory[99] != 7)
		return __LINE__;
	kfree(memory);
	return kmalloc_array(~0ul, 16, GFP_KERNEL) ? __LINE__ : 0;
}

int lkpi_check(void)
{
	int (*const checks[])(void) = { check_text, check_memory, check_queues, check_time };
	unsigned int i;
	int line;

	for (i = 0; i < ARRAY_SIZE(checks); i++) {
		line = checks[i]();
		if (line)
			return line;
	}
	return bound ? ask_displays(bound) : __LINE__;
}

static const struct pci_device_id card_ids[] = {
	{ PCI_DEVICE(0x1af4, 0x1050) },
	{ 0 },
};
MODULE_DEVICE_TABLE(pci, card_ids);

static struct pci_driver card_driver = {
	.name = "hxlkpi-check",
	.id_table = card_ids,
	.probe = card_probe,
	.remove = card_remove,
};
module_pci_driver(card_driver);

MODULE_LICENSE("GPL");
