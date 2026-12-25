# Зміни

## 0.1.0

Перший випуск HamixOS: live-система на мікроядрі MicroHX для x86_64, aarch64 і riscv64.

### Що є

- мікроядро MicroHX у стилі seL4: capability, без heap, MCS-планувальник, SMP;
- user space на Rust: `hxroot`, `hxproc`, `hxvfs`, `hxnet`, `hxdev` та інші сервери, C-бібліотека `hxlibc`, порт `std`;
- оболонка `hxsh`, утиліти, вхід і права POSIX, copy-on-write ФС `hxfs`;
- керування користувачами `pw`, журнал входів `who`, `last`, `lastlogin`;
- DMA кожного драйвера обмежено власним `IoSpace`, якщо IOMMU ввімкнено;
- робочий стіл Nook на власному сервері Wayland;
- live-образ ISO: CD, флешка й Ventoy, UEFI і BIOS ([опис](docs/ISO.md));
- клавіатура і миша: PS/2, USB через xHCI та EHCI, virtio;
- мережеві карти virtio, Intel e1000, e1000e та igb ([опис](docs/DRIVERS.md#дротові-мережеві-карти)).

### Ліцензія

- система — GPL-3.0-or-later, `hxlibc` і бібліотеки, що вбудовуються в програми, — MPL-2.0.

### Експериментальне

- Intel igc (I225, I226) та I217–I219, Realtek RTL8169, RTL8168/8111, RTL8125: драйвери перевірено лише на моделі, на
  справжніх картах їх ще ніхто не запускав;
- USB-концентратори за EHCI, зокрема вбудовані в чипсети Intel 5–7 серій, перевірено лише на моделі.

### Обмеження

- USB-концентратори за xHCI не підтримуються;
- систему ще не можна встановити на диск;
- немає Wi-Fi, прискорення графіки на справжніх GPU і Bluetooth;
- образ стартує з `iommu=off`: обмеження DMA через IOMMU перевірено лише в QEMU, вмикається записом меню «IOMMU protection»;
- hxboot не підписаний, Secure Boot треба вимкнути;
- Orange Pi Zero 2W (Allwinner EMAC) — у версії 0.1.1.
