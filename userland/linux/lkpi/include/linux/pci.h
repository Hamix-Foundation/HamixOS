/* SPDX-License-Identifier: GPL-2.0-or-later */
#ifndef HXLKPI_PCI_H
#define HXLKPI_PCI_H

#include <linux/device.h>
#include <linux/io.h>
#include <linux/module.h>
#include <linux/types.h>

#define PCI_ANY_ID (~0u)
#define PCI_STD_NUM_BARS 6
#define PCI_CAP_ID_VNDR 0x09
#define PCI_CAP_ID_MSI 0x05
#define PCI_CAP_ID_MSIX 0x11
#define PCI_IRQ_INTX (1 << 0)
#define PCI_IRQ_MSI (1 << 1)
#define PCI_IRQ_MSIX (1 << 2)
#define PCI_IRQ_ALL_TYPES (PCI_IRQ_INTX | PCI_IRQ_MSI | PCI_IRQ_MSIX)
#define IORESOURCE_MEM 0x200
#define IORESOURCE_PREFETCH 0x2000

struct resource {
	resource_size_t start;
	resource_size_t end;
	unsigned long flags;
};

struct pci_dev {
	u16 vendor;
	u16 device;
	u16 subsystem_vendor;
	u16 subsystem_device;
	u32 class;
	u8 revision;
	unsigned int irq;
	bool msi_enabled;
	bool msix_enabled;
	struct resource resource[PCI_STD_NUM_BARS];
	struct device dev;
	size_t function;
};

struct pci_device_id {
	u32 vendor, device;
	u32 subvendor, subdevice;
	u32 class, class_mask;
	unsigned long driver_data;
};

struct pci_driver {
	const char *name;
	const struct pci_device_id *id_table;
	int (*probe)(struct pci_dev *pdev, const struct pci_device_id *id);
	void (*remove)(struct pci_dev *pdev);
	struct pci_dev *bound;
};

#define PCI_DEVICE(vend, dev) \
	.vendor = (vend), .device = (dev), .subvendor = PCI_ANY_ID, .subdevice = PCI_ANY_ID
#define PCI_VDEVICE(vend, dev) PCI_DEVICE(PCI_VENDOR_ID_##vend, dev)

int pci_register_driver(struct pci_driver *driver);
void pci_unregister_driver(struct pci_driver *driver);
int __must_check pci_enable_device(struct pci_dev *pdev);
int pci_read_config_byte(const struct pci_dev *pdev, int where, u8 *value);
int pci_read_config_word(const struct pci_dev *pdev, int where, u16 *value);
int pci_read_config_dword(const struct pci_dev *pdev, int where, u32 *value);
u8 pci_find_capability(struct pci_dev *pdev, int capability);
u8 pci_find_next_capability(struct pci_dev *pdev, u8 after, int capability);
void __iomem *pci_iomap_range(struct pci_dev *pdev, int bar, unsigned long offset, unsigned long most);
void __iomem *pci_iomap_wc(struct pci_dev *pdev, int bar, unsigned long most);
int pci_alloc_irq_vectors(struct pci_dev *pdev, unsigned int least, unsigned int most, unsigned int flags);
int pci_irq_vector(struct pci_dev *pdev, unsigned int index);

#define pci_iomap(pdev, bar, most) pci_iomap_range(pdev, bar, 0, most)
#define pci_iounmap(pdev, memory) iounmap(memory)
#define pci_ioremap_bar(pdev, bar) pci_iomap_range(pdev, bar, 0, 0)
#define pci_resource_start(pdev, bar) ((pdev)->resource[bar].start)
#define pci_resource_end(pdev, bar) ((pdev)->resource[bar].end)
#define pci_resource_flags(pdev, bar) ((pdev)->resource[bar].flags)
#define pci_resource_len(pdev, bar) \
	(pci_resource_end(pdev, bar) ? pci_resource_end(pdev, bar) - pci_resource_start(pdev, bar) + 1 : 0)
#define pci_name(pdev) dev_name(&(pdev)->dev)
#define to_pci_dev(d) container_of(d, struct pci_dev, dev)

static inline void pci_set_drvdata(struct pci_dev *pdev, void *data)
{
	dev_set_drvdata(&pdev->dev, data);
}

static inline void *pci_get_drvdata(struct pci_dev *pdev)
{
	return dev_get_drvdata(&pdev->dev);
}

#define module_pci_driver(driver) \
	int lkpi_module_init(void) { return pci_register_driver(&driver); } \
	void lkpi_module_exit(void) { pci_unregister_driver(&driver); }

#endif
