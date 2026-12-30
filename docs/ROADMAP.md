# HamixOS — Roadmap

HamixOS — Unix-подібна операційна система на Rust, побудована навколо мікроядра **MicroHX** у стилі seL4.
Цілі: мінімальне довірене ядро, повна capability-модель безпеки, однаковий ABI на всіх архітектурах
і жодних сторонніх SDK чи C-бібліотек у базі системи.

Підтримувані архітектури: **x86_64**, **aarch64**, **riscv64**.

Позначення: `[x]` — зроблено і перевірено self-test'ом у QEMU на всіх трьох архітектурах, `[ ]` — заплановано.

---

## 1. Ядро MicroHX

### 1.1 Інфраструктура збірки
- [x] Cargo workspace без зовнішніх залежностей (`microhx/kernel`, `microhx/abi`, `microhx/sys`, `microhx/selftest`, `tools/xtask`)
- [x] Збірка `core` через `build-std` під bare-metal таргети: `x86_64-unknown-none`, `aarch64-unknown-none-softfloat`, `riscv64imac-unknown-none-elf`
- [x] `cargo xtask build | run | test` з вибором архітектури, `--release`, `--smp`, `--memory`, `--gdb`
- [x] Автоматичний self-test у QEMU для всіх архітектур (`cargo xtask test`)
- [x] Швидші тести без втрати перевірок: прошивка UEFI в QEMU без 5-секундного очікування (`-boot menu=on,splash-time=0`), initrd з user space збирається один раз на запуск `xtask` замість кожного з десяти завантажень `test` (x86_64: 58 → 43 с); `cargo xtask system` набирає команди через QMP `input-send-event` пачками по 8 клавіш з очікуванням ехо замість HMP `sendkey` (той додавав 10 мс на кожну подію клавіші — 15 с із 26): x86_64 34 → 21 с, riscv64 39 → 27 с; для швидкої перевірки під час роботи — `--kvm` на x86_64 (`test` 25 с, `system` 16 с); налагоджувальні перевірки ядра (`mdb::verify`, тепер обмежені сусідами слота) лишаються
- [x] Frame pointers і backtrace ядра при паніці
- [x] CI (GitHub Actions): `xtask check` + `xtask test` (debug і release) на кожен коміт
- [x] `clippy` і `rustfmt` як обов'язкові перевірки (`cargo xtask check`, warnings заборонені)
- [x] Профілі конфігурації ядра (`microhx/config/*.cfg`, `--config`): debug-виклики, кількість пріоритетів, розмір root CNode

### 1.2 Завантаження
- [x] x86_64: вхід через PVH (QEMU `-kernel`) і Multiboot2 (GRUB / hxboot), перехід 32 → 64 біт
- [x] aarch64: заголовок Linux arm64 Image (U-Boot `booti`, QEMU), спуск з EL2 в EL1
- [x] riscv64: заголовок RISC-V Image, вхід від OpenSBI (`fw_dynamic`)
- [x] Позиційно-незалежне завантаження на aarch64/riscv64 (будь-яка 2 МіБ-вирівняна адреса)
- [x] Парсер Flattened Device Tree (пам'ять, reserved-memory, `/chosen`, initrd, `stdout-path`, aliases)
- [x] Нормалізована карта пам'яті `BootParams` для всіх протоколів
- [x] Власний протокол завантаження MicroHX (`microhx-boot`: один блок для всіх архітектур, 64-бітний вхід на x86_64)
- [x] **hxboot** для UEFI на x86_64/aarch64/riscv64 з протоколом MicroHX (`cargo xtask test --boot hxboot`)
- [x] hxboot: меню з таймаутом (`timeout N`), вибір стрілками чи цифрою, разове редагування командного рядка (`e`)
- [x] hxboot: BIOS-шлях для старих ПК (MBR + stage 2, long mode з викликами BIOS через реальний режим, FAT16/32, E820, VGA + COM1; `cargo xtask test --boot bios`)
- [x] hxboot: запуск інших ОС і EFI-застосунків (`efi ШЛЯХ АРГУМЕНТИ`, повернення в меню), власний конфіг через `config=` (`cargo xtask test --boot hxboot --chainload`)
- [x] hxboot: запуск з інших розділів і дисків (`volume hdN,M` / `partuuid=`), автовиявлення Windows / Linux в UEFI і BIOS, `chain` для MBR/VBR (`cargo xtask test --boot hxboot|bios --chainload`)
- [x] Розбір ACPI на x86_64: RSDP (з завантажувача або пошуком у EBDA/BIOS) → RSDT/XSDT → MADT (список CPU)
- [x] IOAPIC і Interrupt Source Override з MADT
- [x] ACPI: FADT (SCI, прапорці, `IAPC_BOOT_ARCH` → заборона MSI, `ARM_BOOT_ARCH` → PSCI), MCFG (ECAM); читання таблиць лише через окреме відображення з перевіркою меж і контрольних сум
- [x] ACPI-платформи arm64 без device tree: MADT (GICC/GICD/GICR, GICv2 і GICv3), GTDT, SPCR, FADT (`cargo xtask test --arch aarch64 --boot hxboot --acpi`)
- [x] Таблиці прошивки для root task: `BootInfo.acpi_rsdp` і упакована копія device tree (`BootInfo.fdt`, лише читання)
- [x] ACPI на riscv64 без device tree: MADT (RINTC, PLIC з контекстом hart), RHCT (timebase, ISA-рядки → Sstc), SPCR (`cargo xtask test --arch riscv64 --boot hxboot --acpi`)
- [x] ACPI на riscv64: AIA (IMSIC, APLIC у MADT, адреси файлів IMSIC у RINTC)
- [x] Командний рядок ядра: `loglevel=`, `quiet`, `debug`, `console=none|serial|sbi`, `clock=auto|legacy`, `kpti=`, `spectre=`, `fpu=`, `idle=`, `idle_latency=`, `iommu=off`, `nokaslr`, `clusters=`

### 1.3 Пам'ять ядра
- [x] Higher-half ядро (`0xffffffff80000000`) і пряме відображення всієї RAM (physmap)
- [x] W^X для образу ядра: `.text` RX, `.rodata` R, `.data/.bss` RW+NX
- [x] Вікно пристроїв (device window) з некешованими відображеннями MMIO
- [x] Узагальнені таблиці сторінок: 4 рівні (x86_64, aarch64), Sv39 (riscv64), великі сторінки 2 МіБ / 1 ГіБ
- [x] Жодного heap у ядрі: вся пам'ять після старту віддається користувачу як Untyped
- [x] SMEP/SMAP на x86_64, PXN/UXN на aarch64
- [x] Ширші адресні простори з вибором під час старту: Sv57/Sv48/Sv39 на riscv64, 5-рівневий paging (LA57) на x86_64, 52-бітні адреси (LPA2) на aarch64; `BootInfo.user_top`
- [x] Апаратні теги адресних просторів (PCID на x86_64, ASID на aarch64 і riscv64) замість повного скидання TLB при перемиканні просторів
- [x] KPTI на x86_64: `kpti=on|off|auto` (auto — Intel без `RDCL_NO`), вікно входу в користувацьких таблицях, PCID для ядра і просторів
- [x] KPTI на aarch64: трамплін-вектори, корінь TTBR1 без ядра під час EL0, пари ASID з `TCR.A1`, nG-відображення ядра; `kpti=on|off|auto` (auto — без CSV3 і поза списком безпечних ядер)
- [x] KASLR: PIE-образ ядра з самопереміщенням у ГіБ-вікні (2 МіБ слоти), seed з device tree, hxboot (`EFI_RNG_PROTOCOL`), `RNDR`/`RDSEED`/`RDRAND`; `nokaslr`
- [x] Рандомізація physmap (ГіБ-слоти за розміром RAM) і вікна пристроїв (2 МіБ слоти в 16 ГіБ під образом ядра)
- [x] Адреса відображення в capability Frame/PageTable/IoPageTable — 44 біти номера сторінки (до 2⁵⁶, Sv57 і LA57) замість 48 бітів адреси: за 5 рівнів таблиць `FrameUnmap` і видалення копії не знімали відображення над 2⁴⁸; власник (ASID, домен, VMID) — 15 бітів, тож 64 пули ASID (32 768 адресних просторів); межі перевіряються під час компіляції, «address space size» перевіряє повторне відображення на верхній сторінці

### 1.4 Консоль і налагодження
- [x] UART: 16550 (порт і MMIO, `reg-shift`, `reg-io-width`), PL011, SBI console
- [x] Вибір консолі з `stdout-path` у device tree
- [x] Налагоджувальні системні виклики `DebugPutChar`, `DebugHalt`
- [x] Кільцевий буфер логів ядра (16 КіБ, усі рівні) і рівні error/warn/info/debug; читання з user space через `DebugLogRead`; рядки user space (`DebugPutString`, `DebugPutChar`) теж ідуть у кільце, одним захопленням лока журналу (ABI 2.10; прапорець `DEBUG_STRING_UNLOGGED` — лише на консоль, ним `hxcon` дублює вивід термінала в serial, не засмічуючи журнал)
- [x] Трасування подій ядра (кільце `trace_buffer` у профілі, `DebugTraceControl` / `DebugTraceRead`, `tid` потоків) і per-CPU лічильники (`DebugCounters`: виклики, fastpath, перемикання, переривання, faults, idle)
- [x] GDB-stub через консольний UART (`gdb` / `gdb=nowait`): регістри, пам'ять, точки зупинки, крок, `qOffsets` для KASLR, вивід консолі як `O`-пакети, зупинка на паніці (`cargo xtask test --gdbstub`)

### 1.5 Пастки, переривання, таймери
- [x] x86_64: GDT, TSS з IST для #DF/NMI/#MC, IDT на 256 векторів, `syscall`/`iretq`
- [x] aarch64: таблиця векторів VBAR_EL1, SVC, синхронні винятки, IRQ
- [x] riscv64: `stvec` + `sscratch`, `ecall`, винятки сторінок, переривання
- [x] Контекст користувача зберігається прямо в TCB (один стек ядра на ядро CPU, event-driven ядро)
- [x] Контролери переривань: LAPIC (x2APIC і xAPIC), GICv2, GICv3, PLIC
- [x] Таймери: LAPIC (калібрування через PIT разом із TSC), ARM generic timer, SBI timer
- [x] Idle без окремого потоку: `hlt` / `wfi` на стеку ядра
- [x] IOAPIC (ISA-лінії з override, GSI 16–63) і видача MSI-векторів 64–206 на x86_64 (`IrqControlGetMsi`)
- [x] Перевірка MSI на реальному PCI-пристрої: self-test як драйвер `edu` у user space (ECAM з MCFG чи device tree, BAR, capability MSI) на x86_64, riscv64 (IMSIC) і aarch64 (ITS)
- [x] RISC-V AIA: APLIC (direct і MSI), IMSIC, MSI через `IrqControlGetMsi`; переривання RTC goldfish у self-test (`-- -M aia=aplic`, `aia=aplic-imsic`)
- [x] GIC ITS (MSI на arm64): LPI, таблиці Devices/Collections, черга команд, `MAPD`/`MAPC`/`MAPTI`/`INV`/`DISCARD`/`SYNC`, IRQ 1024–1087, DeviceID у `IrqControlGetMsi`; з device tree і з MADT
- [x] Tickless-режим: таймер програмується абсолютним дедлайном на кінець кванту лише за наявності конкурента з тим самим пріоритетом; idle і самотній потік без переривань
- [x] TSC-deadline на x86_64 (запасний варіант — one-shot LAPIC), Sstc (`stimecmp`) напряму на riscv64 (запасний варіант — SBI), `clock=legacy`
- [x] `DebugClock`: лічильник переривань таймера, час і частота годинника ядра

### 1.6 Capability-система
- [x] 128-бітне кодування capability, слоти CNode по 32 байти (cap + вузол MDB)
- [x] CSpace з radix-деревом CNode і guard-бітами, пошук за CPtr довільної глибини
- [x] Дерево деривації (MDB): copy, mint, move, mutate, delete, revoke
- [x] Права: read / write / grant / grant-reply; бейджі на endpoint і notification
- [x] Фіналізація об'єктів при видаленні останньої capability
- [x] Ітеративне видалення: глибокі ланцюжки CNode/TCB не переповнюють стек ядра
- [x] Переривані (preemptible) довгі операції: видалення великих CNode (жнець із глобальним станом замість zombie-capability), revoke, скидання untyped частинами перед retype; перезапуск syscall після витіснення
- [x] Rotate для CNode (`CNodeRotate`), атомарний swap двох слотів (зокрема сусідніх у дереві деривації)
- [x] Перевірка інваріантів MDB у debug-збірках після кожної операції CNode і retype (двозв'язність, відсутність циклів і порожніх слотів у списку)

### 1.7 Об'єкти ядра
- [x] Untyped: retype у будь-які об'єкти, повторне використання після revoke, обмеження для device untyped
- [x] TCB: Configure, SetSpace, SetIpcBuffer, SetPriority + MCP, SetSchedParams, SetTimeoutEndpoint, Read/WriteRegisters, Resume, Suspend
- [x] Endpoint, Notification, Reply (явні reply-об'єкти, як у seL4 MCS)
- [x] Frame 4 КіБ / 2 МіБ / 1 ГіБ: Map, Unmap, GetAddress
- [x] PageTable (рівень визначається при Map), VSpace, ASID control / ASID pool
- [x] IRQ control / IRQ handler: прив'язка переривання до notification, Ack, Clear
- [x] SchedContext і SchedControl (MCS): Configure, Bind/Unbind/UnbindObject, Consumed, `TcbSetSchedParams`
- [x] Облік часу для моніторів (ABI 2.13, [опис](microhx/ARCHITECTURE.md)): `SchedContextTotal` — загальний час процесора контексту в мікросекундах, що не скидається читанням (на відміну від `Consumed`); `SchedControlIdleTime` — час простою свого CPU і час від старту, лише з capability `SchedControl` (не налагоджувальний виклик, працює і в `production`); на них `hxproc` 2.3 будує `kern.cp_times` і `ki_runtime`
- [x] Час CPU усіх потоків процесу (ABI 2.14, [опис](microhx/ARCHITECTURE.md)): `SchedContextSetAccount` приєднує контекст планування до «рахунку», `hxrt` приєднує кожен новий потік до головного контексту, тож `SchedContextTotal` головного дає час процесу; `hxroot` 1.2 `server(index)` і `hxproc` 2.4 `server(index)` показують сервери системи, `kern.proc.all` віддає їх із `P_SYSTEM`; тест `process cpu accounts` у self-test
- [ ] Процес сам вирішує, чи приєднати потік до рахунку: процес, що навмисно не приєднує потоки, недорахується в `hxtop`. Чесніше — щоб рахунок призначав той, хто дає пам'ять (`hxproc`/`hxroot`), а не сам процес
- [x] TLS base для потоку (`fs_base` / `tpidr_el0` / `tp` через окремий виклик `TcbSetTlsBase`)
- [x] IOPort-capability на x86_64: `IoPortControlIssue`, In/Out 8/16/32, бітмапа виданих портів, порти ядра зарезервовані
- [x] IOMMU: VT-d, AMD-Vi, SMMUv3, RISC-V IOMMU — DMA тільки через capability (`IoSpace`, `IoPageTable`, `IoDevice`, `FrameMapIo`, збої через `IoSpaceControlFault`, дзвіночок MSI в кожному IoSpace)
- [x] Device untyped для всього фізичного простору поза RAM і пристроями ядра; некешовані device frames
- [x] Віртуалізація: VCPU-об'єкти (VMX, EL2, H-extension) — `Vcpu`, `GuestSpace`, stage-2 / EPT / G-stage через `PageTableMapGuest` і `FrameMapGuest`, виходи гостя повертаються монітору з `VcpuRun`

### 1.8 IPC
- [x] Синхронний Call / Send / Recv / ReplyRecv / NBSend / NBRecv
- [x] Регістровий ABI, однаковий на всіх архітектурах: CPtr, MessageInfo, 4 message-регістри, reply, номер виклику
- [x] IPC-буфер (1 КіБ) для до 120 слів і передачі capability
- [x] Передача capability через grant і unwrapping бейджів
- [x] Notifications: signal, wait, poll, прив'язка до TCB
- [x] Доставка page fault і невідомих syscall як IPC-повідомлення до fault-обробника
- [x] Fastpath IPC для `Call` і `ReplyRecv` з коротким повідомленням (до 4 регістрів, без capability)
- [x] Fastpath `ReplyRecv` і для сервера з прив'язаною notification, поки вона не активна і не позичила свій SchedContext (раніше будь-яка прив'язка вимикала fastpath; так очікують сервери з кільцями `hxproto`); self-test «server with a bound notification»
- [x] Повернення через `sysret` на x86_64, коли `rcx == rip` і `r11 == rflags`
- [x] Прямий перехід (direct switch) на отримувача без проходу через планувальник
- [x] Timeout-faults (MCS): окремий endpoint, badge SchedContext і спожитий час
- [x] Донорство SchedContext через `Call` / `Reply` (зокрема у fastpath) і через notification
- [x] Бенчмарк round-trip IPC і порожнього syscall у тактах для кожної архітектури (`ipc benchmark` у self-test)
- [x] Бенчмарк IPC між різними адресними просторами (`ipc benchmark across address spaces`; під KVM +0–4%)

### 1.9 Планувальник
- [x] 256 пріоритетів, O(1) вибір через бітмапу, round-robin з квантом 20 мс, облік часу в тіках годинника
- [x] Витіснення за таймером, Yield
- [x] Максимальний контрольований пріоритет (MCP) проти ескалації пріоритетів
- [x] MCS: бюджети і періоди, sporadic servers (до 8 refills), черга release на кожен CPU, пасивні сервери, донорство часу через IPC
- [x] Домени (часове розділення): `domains` у профілі, capability `DomainSet` (`DomainSetSet`, розклад `DomainSetSchedule` під час роботи), черги планувальника на кожен домен, межа домену як дедлайн tickless-таймера
- [x] Енергозбереження в idle: стани `poll` / `hlt`·`wfi` / глибокі (MWAIT C2–C7, PSCI `CPU_SUSPEND`, SBI HSM `hart_suspend`, `idle-states` з device tree), губернатор з прогнозом за історією простоїв, `idle=`, `idle_latency=`, `DebugIdle`

### 1.10 Багатоядерність
- [x] Запуск вторинних ядер: INIT-SIPI-SIPI (x86_64), PSCI `CPU_ON` через hvc/smc (aarch64), SBI HSM (riscv64)
- [x] Per-CPU структури: черги планувальника, поточний потік, власник FPU, активний VSpace, стек ядра, GDT/TSS
- [x] IPI (LAPIC, GIC SGI, SBI IPI) і TLB shootdown з очікуванням підтвердження
- [x] Великий лок ядра (ticket lock) з обслуговуванням міжпроцесорних запитів під час очікування
- [x] Кластеризований multikernel замість великого лока: `clusters=N`, лок на кластер, RAM і Untyped поділені між кластерами, IPC, faults і таймер під локом свого кластера, решта — під усіма локами по порядку, межа кластера лише для сигналів notification (`BootInfo.clusters`, `cpu_cluster`, `UntypedDesc.cluster`, ABI 2.2)
- [x] Прив'язка потоку до CPU через SchedContext (`SchedControlConfigure`), міграція між ядрами разом зі станом FPU
- [x] TLB shootdown лише тим CPU, де VSpace активний або його тег ще живий у TLB
- [x] Балансування навантаження між CPU: маска CPU у `SchedControlConfigure`, розміщення на вільний CPU при пробудженні, підбирання готових потоків перед простоєм, IPI-підштовхування простоюючих CPU
- [x] Балансування для всього user space ([опис](microhx/ARCHITECTURE.md#балансування-навантаження)): раніше `hxrt` і `hxspawn` задавали маску `0`, тож кожен потік і процес був прибитий до `pid % ncpus` і балансування не працювало зовсім. Тепер `CLUSTER_CPUS` (ABI 2.15) робить їх рухомими в межах кластера; розміщення при пробудженні — wake-affine для синхронних викликів і найменш навантажений CPU замість першого-ліпшого; fastpath `Call`/`ReplyRecv` притягує рухомого партнера на свій CPU; когерентність кеша інструкцій після міграції (`SCTLR_EL1.UCT/UCI` на aarch64, `fence.i` при зміні hart на riscv64, `hxrt::cache::sync_instructions`). Self-test «smp wake-affine calls»
- [x] Швидше малювання `nook-ui`: `hxdraw::fill_shape` рахує покриття лише на краях форми і пропускає суцільну середину рамок і тіней, заокруглений прямокутник малюється суцільним тілом плюс смуги кутів — кадр при наведенні 29 мс → 1,4 мс (хост, release); `cargo xtask system` міряє `hxtop` під час руху миші в Nook
- [x] «ring set changed free slots» (`hxproto-test`, рідко; знайдено і виправлено 2026-12-24): `hxrt` пам'ятав лише 64 звільнені діапазони адрес, решту губив, тож адреси зсувалися і раз на ~85 наборів кілець з'являлася нова таблиця сторінок (слот і сторінка назавжди). Те саме стосувалося `mmap`/`munmap`. Список тепер росте до 16 384 діапазонів; тест «fragmented address space» у `hxrt-test`, 400 раундів без жодного втраченого слота
- [ ] Разовий збій `hxinit` 2026-12-12 (`getty` вбивали й перезапускали, доки його не вимкнули): причину не знайдено, більше не повторювався

### 1.11 Безпека і коректність
- [x] Ядро ніколи не торкається пам'яті користувача напряму — тільки через physmap фреймів з capability
- [x] Санітизація регістрів користувача (сегменти, прапорці, `spsr`, `sstatus`)
- [x] Spectre-захист (`spectre=auto|on|off`): x86_64 — IBRS на вході чи eIBRS, STIBP/SSBD, VERW на виході, заповнення RSB і IBPB при зміні адресного простору, retpoline, `lfence` після `swapgs`; aarch64 — BHB-петля за MIDR, `SMCCC_ARCH_WORKAROUND_1` без CSV2; маскування індексів (`nospec::index`) на всіх архітектурах
- [x] Fuzzing системних викликів з user space: окремий CSpace, type-aware режим, watchdog на sporadic SC, `MICROHX_FUZZ` / `MICROHX_FUZZ_SEED`
- [x] Fuzzing з кількох потоків на різних CPU одночасно (спільні об'єкти ядра) і з покриттям: профіль `coverage` (SanitizerCoverage, `DebugCoverage`), корпус і мутації
- [x] Формальна модель інваріантів capability-дерева: вичерпна перевірка всіх досяжних станів справжнього коду MDB ядра проти абстрактної специфікації дерева деривації (`cargo xtask model`, CI); знайшла і закрила зміну бейджа через `Mutate`/`Rotate`
- [x] Стабілізація і версіонування `microhx-abi`: версія у `BootInfo.abi_version`, зліпок ABI (`microhx/abi/abi.snapshot`), який `xtask check` звіряє і вимагає підняти minor за додавання та major за зміну
- [x] `cargo xtask system`: бюджет кроку — 90 с тиші (дедлайн зсувається з кожним новим виводом), а не 90 с загалом, зі стелею в 4 бюджети: `hxlibc-test` під TCG на riscv64 доходив до кінця, але не вкладався в 90 с
- [x] Асемблерні вставки не міняють секцію для наступних: `ap.S` закінчувався в `.rodata`, і `global_asm!` з `x86_vmx_run` без власної секції, потрапивши з ним в одну одиницю кодогенерації, опинявся в невиконуваній пам'яті (паніка «kernel exception 14 (error 0x11)» у `vcpu guests` з IOMMU під KVM, 2026-12-12, після змін планувальника, що пересунули розбиття). Усі `.S` трьох архітектур тепер у `.pushsection`/`.popsection`, вставки віртуалізації явно в `.text`
- [x] `SchedContextYieldTo` і точний облік спожитого часу round-robin SchedContext без конкуренції
- [x] Копія device tree для root task без `kaslr-seed` і `rng-seed` (раніше user space бачив вхід KASLR); ELF root task перевіряється цілком (межі `PT_LOAD`, `filesz ≤ memsz`) замість паніки на індексації
- [x] Debug-перевірка MDB (`mdb::verify`) проходила увесь список деривації після кожної операції CNode і retype (O(n²) на десятках тисяч capability; кожна спільна сторінка образу — ще одна capability, тож у debug-збірці кожен запуск програми сповільнювався з часом роботи системи: `/bin/true` у `hxsh` під TCG ~120 мс, з них ~35 мс — обхід MDB). Тепер вона перевіряє прямі й зворотні посилання і відсутність циклу в межах 64 сусідів зміненого слота; повний список перевіряє `cargo xtask model`. Тепер `/bin/true` ~75 мс під TCG (у `--release` ~50 мс)

### 1.12 Root task і самоперевірка
- [x] Самотест ядра в профілі `compact` (виправлено 2026-12-24): бракувало слотів кореневого CNode (2¹⁰) на x86_64 — тести не повертали своїх; самодостатні тепер повертають (`run_and_release`)
- [x] Завантаження root task з initrd (ELF у cpio-архіві, розділ 1.13), побудова його VSpace і CSpace
- [x] BootInfo: регіони слотів, список Untyped, IPC-буфер
- [x] `microhx-sys`: обгортки системних викликів і викликів об'єктів
- [x] `microhx-selftest`: retype, IPC, бейджі, notifications, faults, revoke, витіснення, межі пріоритетів
- [x] FPU/SIMD у user space з лінивим збереженням контексту (x87/SSE/AVX через XSAVE/FXSAVE, NEON, F/D)
- [x] SVE на aarch64 і V-розширення на riscv64: стан змінного розміру в сторінці потоку (`TcbSetVectorState`), лінива пастка, ABI 1.1
- [x] Дешевше перемикання FPU: адаптивний режим (eager-завантаження для потоків, що постійно ним користуються, звільнення FPU від неактивного власника), `fpu=adaptive|lazy|eager`; round trip IPC з чужим власником FPU — ~100% замість ~200%
- [x] Нестабільний поріг глобальних входів у «clustered multikernel» (до 549 при межі 300): клієнт з кластера 1 після роботи паркувався на notification кластера 0, і кожен `Wait` через межу кластера (`IllegalOperation`) був глобальним входом у циклі; тепер він паркується на notification свого кластера — 3 глобальні входи на 6000 викликів
- [x] Прогноз простою під TCG у профілях `coverage`/`compact` (aarch64, riscv64): за шумної історії губернатор вважав тривалість невідомою і йшов у глибокий стан, хоча всі недавні простої були коротші за його час перебування (до 268 з 300 глибоких входів); тепер запасний прогноз — найдовший з недавніх простоїв, як intercepts у TEO-governor (7–9 з 300)
- [x] Поріг у `ipc benchmark with an fpu owner` нестабільний під TCG (пауза хоста роздувала мінімум однієї серії в 1,6 раза): якщо поріг перевищено, вимірювання повторюється до трьох серій і береться найкращий мінімум — справжній регрес видно в кожній серії, а випадкова пауза хоста — лише в одній

### 1.13 Що потрібно ядру для user space
- [x] Читання лічильника часу з user space без syscall: `rdtsc` (x86_64), `CNTVCT_EL0` (aarch64), `rdtime` через `scounteren` (riscv64) — той самий лічильник, що й годинник ядра; частота в `BootInfo.counter_frequency`, `microhx_sys::counter` (зсуву немає: лічильник монотонний від скидання, реальний час — справа `hxtime`)
- [x] Обробник збоїв як пейджер: `FrameMapReply(reply, rights, attrs)` відображає фрейм у VSpace потоку, що чекає на цій Reply відповіді на VM fault, за адресою збою (вирівняною на розмір фрейму) і відновлює потік — один виклик замість map + reply, і пейджеру не потрібна capability VSpace клієнта; без потрібної таблиці сторінок дає `FailedLookup` і лишає потік у збої, на Reply без VM fault — `IllegalOperation`; заміна вже відображеної сторінки (copy-on-write) — `FrameUnmap` старого фрейму і потім `FrameMapReply` (основа для `fork` і `mmap` у user space)
- [x] Асинхронне перенаправлення потоку для сигналів: `TcbRedirect` за одну операцію зупиняє потік, скасовує його IPC чи fault, повертає старі регістри зі статусом (`INTERRUPTED`/`FAULT`) і ставить новий pc, sp (`SP_BELOW` — нижче старого стека) і аргумент; перерваний виклик після sigreturn повертає нову помилку `Interrupted` (основа `EINTR`/`SA_RESTART`)
- [x] Таймери для user space: об'єкт `Timer` (`TimerSetNotification`, `TimerArm(deadline, period)`, `TimerCancel`) сигналить notification у дедлайн в тіках лічильника з `BootInfo.counter_frequency`; одноразові й періодичні (період ≥ 50 мкс, пропущені періоди пропускаються за O(1)); черга таймерів на кожен CPU мультиплексована з таймером ядра без втрати tickless; основа для `nanosleep`, тайм-аутів `poll`/`kqueue` і `timer_create`
- [x] Масштабування таймерів: черга кожного CPU — інтрузивна pairing heap у самих об'єктах `Timer` (вставка O(1), мінімум і видалення довільного таймера — O(log n) амортизовано, без heap ядра); `TimerRead` повертає, чи озброєний таймер, його дедлайн і кількість спрацювань від попереднього читання (основа `timer_gettime` і `timer_getoverrun`)
- [x] Initrd як архів (cpio `newc`, парсер `microhx_boot::cpio`): ядро запускає з нього лише root task (`hxroot` чи `roottask=`), а сам архів копіює у фрейми по 2 МіБ і віддає root task (запис `INITRD`, відображення лише для читання)
- [x] `BootInfo`: записи `extra` (як extra bootinfo у seL4) — командний рядок ядра, framebuffer з hxboot (адреса, розмір, геометрія, формат; пам'ять — через device untyped), 32 байти ентропії (ChaCha20 з пулу seed hxboot, device tree і CPU RNG), initrd; частота лічильника часу
- [x] Ентропія на riscv64 з розширення Zkr: CSR `seed` читається з тимчасовим `stvec`, тож без Zkr чи без дозволу OpenSBI (`mseccfg.SSEED`) пастка просто дає «немає джерела»; 64 біти — з чотирьох відповідей `ES16`, `DEAD` вимикає джерело; живить і KASLR, і пул ентропії (QEMU у тестах — з `zkr=true`, перевірено і без нього)
- [x] Керування живленням: capability `PlatformControl` (`BootInfo.platform_control`) — reset і power off через PSCI `SYSTEM_RESET`/`SYSTEM_OFF` і SBI SRST; на x86_64 reset у ядрі (регістр скидання FADT, `0xcf9`, контролер клавіатури, triple fault), а вимкнення лишається за `hxacpi` (потрібен `\_S5` з AML); кожен прогін self-test закінчується через неї
- [x] Повернення пам'яті initrd: пам'ять архіву розміщена з вирівнюванням під найбільший шматок і видана root task як Untyped (по одному на кожен біт розміру), а фрейми initrd — їхні діти (запис `INITRD_MEMORY`); `CNodeRevoke` цих Untyped знімає відображення архіву, і пам'ять (уже обнулена) знову годиться для retype
- [x] Передача консолі: `PlatformControlReleaseConsole` віддає UART ядра (device Untyped на його сторінку чи `IoPort` на COM1, разом з типом, адресою, `reg-shift` і шириною регістрів) один раз; далі вивід ядра і `DebugPutChar` йдуть лише в журнал ядра, а на паніці ядро забирає UART назад; відмова, якщо працює GDB-stub або на сторінці UART є інші пристрої ядра; framebuffer і так доступний user space через device untyped; self-test наприкінці переходить на власний драйвер UART і друкує через нього вердикт
- [x] Вивід паніки ядра на framebuffer (`panic_screen` у профілі, вимкнений лише в `compact`): екран у стилі старого HamixOS — червоне тло, «KERNEL PANIC», причина з перенесенням слів, хвіст журналу ядра, підказка зробити фото і «System halted»; сітка 8×16 як у текстовому режимі (80×25 на 1280×800), шрифт font8x8 (public domain) у `microhx_boot::font`; ядро відображає framebuffer, не забираючи його в user space; `cargo xtask panic-screen` запускає ядро з `panic_test` через hxboot, знімає екран через монітор QEMU і читає текст назад тим самим шрифтом
- [x] Журнал завантаження на екрані: від відображення framebuffer ядро малює на ньому те саме, що йде на консоль (рівні до `loglevel`, вивід user space), сірим по чорному (тепер шрифтом Terminus у розкладці `hxcon`), перемальовуючи лише змінені клітинки; рядки, виведені ще до відображення, зберігаються в сітці на 256 колонок і перекомпоновуються під екран; ESC-послідовності пропускаються, не-ASCII стає `?`. `PlatformControlReleaseScreen` (ABI 2.10) зупиняє малювання назавжди — `hxroot` викликає його, коли віддає framebuffer через `hxplatform framebuffer()`, і далі екран веде `hxcon`, який показує журнал з початку; вмикається разом з `panic_screen`; `cargo xtask boot-screen` запускає `hxroot` лише з `hxtime` і читає журнал ядра й сервера з екрана на всіх трьох архітектурах
- [x] Заставка завантаження (`splash=console|logo|mixed`, типово для системного образу — `logo`): логотип із `logo.svg` (кольори темної схеми, білий) по центру і смуга прогресу під ним. `cargo xtask logo` генерує `microhx/boot/src/logo.rs` зі SVG (SVG у репозиторії немає, тож `check` цього не звіряє); малювання — спільний `microhx_boot::splash` (цілочисельне згладжування багатокутників), тому `hxboot`, ядро і `hxcon` малюють однаково. Етапи прогресу в одному місці (`splash::KERNEL_READ … INIT_STARTED`): `hxboot` малює заставку одразу після вибору пункту меню і просуває смугу за завантаженими файлами (у режимі `logo` текстовий вивід UEFI приглушено), ядро продовжує її, `hxcon` (протокол 1.2: `boot_progress`, `boot_finished`) не очищує екран, а підхоплює заставку й плавно анімує смугу, `hxinit` звітує прогрес за записами `hxinit.conf` і після останнього оголошує кінець — тоді заставка зникає і лишається консоль. `mixed` — звичайна консоль, над якою шаром лежать логотип і смуга (краї логотипа змішуються з текстом під ним; коли текст під заставкою змінюється чи прокручується, ці клітинки перемальовуються і заставка лягає зверху знову). `cargo xtask run --splash <режим>` вибирає режим. Режим `hxcon` дізнається через `hxplatform splash()` (1.2). Рання консоль ядра тепер малює шрифтом Terminus з тією ж розкладкою, що й `hxcon`, тож перехід від ядра до `hxcon` не змінює вигляду; `hxcon` відтворює журнал синхронно до першого кадру. `cargo xtask boot-screen` перевіряє і текст, і (у режимі `mixed`) логотип зі смугою за пікселями та що журнал видно; перевірено вручну знімками QMP: меню → заставка 12 → 25 → … → 100% → консоль
- [x] IPC між кластерами (`clusters=N`), рішення: ядро не передає IPC через межу кластера (так лишається, перевіряє «clustered multikernel»); звичайні системи працюють з `clusters=1` (за замовчуванням); для великих NUMA-машин кожен кластер має власні екземпляри серверів, а між кластерами — лише кільця в спільній пам'яті з сигналом notification (як URPC у Barrelfish, ті самі кільця, що в 2.1); так шляхи IPC не беруть чужих локів і не стрибають між кешами вузлів

---

## 2. Платформа user space

Ядро не знає про файли, процеси POSIX і користувачів. Усе це — сервери в user space, з'єднані IPC
і capability. Кожен компонент отримує лише ті capability, які йому видано явно. Схема запуску:
`MicroHX → hxroot → hxmm, hxproc, hxdev, hxvfs → hxinit (PID 1) → сервіси і login`.

Розкладка дерева: `userland/{abi,rt,proto,libc,servers/*,drivers/*,init,utils/*}` (`abi` — формати між процесами, як-от блок старту).

### 2.1 Середовище виконання і протоколи
- [x] Таргети user space `*-unknown-hamixos` (`userland/targets`): hard float/SIMD, static PIE з `--image-base=0x200000`, повний RELRO, ELF TLS local-exec, `cfg(target_os = "hamixos")`; IPC-буфер у `microhx-sys` на цих таргетах — `#[thread_local]` (раніше один глобальний на всі потоки), а `invoke` торкається буфера лише за понад 4 аргументів чи передачі capability
- [x] Помилка TLS на x86_64 (знайдено 2026-12-07): покажчик потоку зсувався на `memsz`, вирівняний до 16, а лінкер рахує зміщення від вирівнювання сегмента `PT_TLS`; коли `memsz` не кратний 16, усі змінні TLS зсувались на 8 байтів (у `hxstd-test` — збій у `std::thread::spawn`). Тепер блок вирівнюється до 16, а дані кладуться за вирівнюванням сегмента; перевірка початкових значень `thread_local!` у `hxstd-test`
- [x] `hxrt` — нативний `no_std` runtime на Rust ([опис](userland/HXRT.md)): `_start` і самопереміщення static PIE (`R_*_RELATIVE`), TLS з `PT_TLS` (варіанти I/II), слоти CSpace (бітова мапа) і пам'ять з Untyped, глобальний аллокатор (класи розмірів + сторінкові прогони зі злиттям, великі сторінки понад 256 КіБ), `Mutex` на notification (benaphore), потоки з guard-сторінкою стека, `join`, від'єднанням і повторним використанням TCB/SchedContext/стеків, обгортки `Endpoint`/`Notification`/`Reply`; `hxrt-test` на всіх трьох архітектурах
- [x] `hxproto` — опис IPC-протоколів серверів як типізованих Rust-повідомлень ([опис](userland/HXPROTO.md)): макрос `protocol!` дає клієнт, трейт сервера, диспетчер і enum помилок; канонічне суворе кодування (перші 4 слова в регістрах, до 120 слів через IPC-буфер, `Bytes<N>`, `Option`, масиви, кортежі), до трьох capability на повідомлення з розгортанням бейджа власного endpoint, вікно прийому лише на час `recv`; `hxproto-test` на всіх трьох архітектурах. Великі дані йдуть не через спільні сторінки в окремих повідомленнях, а через кільця (пункт нижче)
- [x] Версіонування протоколів: рукостискання `(id, major, minor)` при `Client::connect`, зліпок `userland/proto/proto.snapshot` (розділ `wire` + кожен протокол) з правилами `abi` у `xtask check` і `cargo xtask proto --update`
- [x] Структури як типи полів `hxproto` (`stat`, `dirent`, ...): макрос `structure!` дає Rust-структуру з `Wire` (поля по черзі, розміри й capability — суми полів), визначення збираються з усіх повідомлень разом із вкладеними і пишуться в зліпок окремими рядками (wire 1.2); `hxproto-test` на всіх трьох архітектурах
- [ ] Переліки з даними як типи полів `hxproto` (`enum` з тегом-словом) — разом із першим сервером, якому вони потрібні
- [x] Відкладені відповіді в `hxproto` ([опис](userland/HXPROTO.md#сервер)): `Caller::defer()` забирає Reply-об'єкт, `Listener` бере запасний з пулу, `Deferred::reply` відповідає з будь-якого потоку, знищений `Deferred` дає `Broken`; основа блокуючих `read`, `pipe`, `wait`; `hxproto-test` на всіх трьох архітектурах
- [x] Кілька capability в одному повідомленні: вікно прийому з 1–3 слотів поспіль у `receive_depth` (ABI 2.6, сумісне з попереднім форматом), `hxrt::space::alloc_slots`, `hxproto` до трьох capability (`wire` 2.0) ([опис](microhx/ARCHITECTURE.md#передача-capability)); self-test у `hxrt-test` і `hxproto-test` на всіх трьох архітектурах
- [ ] `SCM_RIGHTS` з більш ніж трьома дескрипторами: передача частинами по три (або через кільце) — разом із сокетами
- [x] Кільця запитів у спільній пам'яті між клієнтом і сервером ([опис](userland/HXPROTO.md#кільця)): пара SPSC-кілець (запити і завершення) зі сторінок сервера, записи — ті самі повідомлення протоколу з тим самим `Dispatch`, notification лише сплячому споживачу (Деккер з `SeqCst`-бар'єром), клієнт тримає в польоті не більше місткості, тож сервер ніколи не блокується; перевірка індексів і записів від недовіреного клієнта, відкликання сторінок при закритті і їх повторне використання; `Listener` чекає на запити і сигнали кілець одним `Recv` через прив'язану notification
- [ ] Кільця між кластерами (`clusters=N`, розділ 1.13): схема вже обходиться лише `Signal` через межу кластера, але кільця відкриваються через IPC — потрібне налаштування спільним батьком (`hxroot`) і потоки `hxrt` у чужому кластері для тесту з `clusters=2`
- [ ] Спільні буфери даних для кілець (сторінки файлів для read/write без копіювання) і квоти пам'яті кілець на клієнта (зараз до 64 кілець на `Listener` без обліку) — разом із `hxvfs` і `hxmm`
- [x] Простір імен процесу ([опис](userland/HXROOT.md#простір-імен)): таблиця `ім'я → CPtr` у блоці старту (`start` 2.0, до 16 імен), `hxrt::lookup`; `hxroot` створює endpoint на ім'я (`>ім'я` — сервер з усіма правами, `<ім'я` — клієнт з бейджем свого номера процесу), відхиляє другого живого постачальника і знищує endpoint, коли сервер зупиняється (клієнти отримують помилку, а не зависають); `hxroot-test` на всіх трьох архітектурах
- [ ] Простір імен з файла конфігурації `hxinit`, вкладені простори (процес передає частину свого дочірньому через `hxproc`) і перепідключення клієнтів до перезапущеного сервера
- [x] Формат initrd: cpio `newc` (той самий, що читає `pax`); читач — `microhx_boot::cpio` (спільний для ядра і user space), запис — `xtask`
- [x] Очікування подій від багатьох серверів: `hxproto::transport::RingSet` — одна notification на набір кілець до будь-яких серверів, 64 групи бітів бейджа, постійний прапорець `sleeping`; замість окремого кільця подій події читаються прямо з кілець завершень (безпечніше: немає пам'яті, спільної для кількох недовірених серверів) ([опис](userland/HXPROTO.md#набір-кілець-чекати-на-багато-серверів)); self-test: 70 кілець до 3 серверів у `hxproto-test` на всіх трьох архітектурах
- [x] Повторне використання адрес у `hxrt` ([опис](userland/HXRT.md#простір-слоти-пам'ять-адреси)): звільнені діапазони зливаються з сусідами й вершиною, best fit з поділом. Раніше понад 64 звільнені діапазони губились, і нові таблиці сторінок «з'їдали» слоти; через це падав `hxproto-test` на riscv64 (2 з 10 прогонів, після виправлення — 10 з 10 чисто); тест `address space reuse` у `hxrt-test`
- [x] Витік capability через IPC-буфер (знайдено і виправлено 2026-12-24, [опис](userland/HXRT.md#простір-слоти-память-адреси)): ріст CSpace між складанням відповіді й `ReplyRecv` затирав IPC-буфер, і клієнт отримував capability на CNode сервера замість своєї; запасний Reply-об'єкт так само псував запит після відкладеної відповіді. Це й було «зависанням» `hxproto-test` у профілі `compact`, а не брак слотів. `hxrt::ipc::keeping_message`; тести в `hxproto-test`, кожен падає без свого виправлення
- [x] `poll` у `hxlibc` ([опис](userland/HXLIBC.md#poll-і-неблокувальний-ввід-вивід)): `hxvfs` 1.6 `poll(events, signal)` — сервер одразу каже готовність і, якщо її немає, зберігає одноразового спостерігача (notification лише на запис, до 8 на канал чи термінал, найстаріший витісняється пробудженням, а той самий клієнт за бейджем заміщає свого без пробудження — це прибрало самопробудження в простої Nook, [опис](userland/HXVFS.md#очікування-подій)); клієнт опитує двічі (без спостерігача, потім з ним) і спить на власному паркувальнику потоку (notification + `Timer`), спільному з futex; канали, термінал `hxcon`, звичайні файли; тести в `hxlibc-test` (тайм-аут, пробудження з іншого потоку, `POLLHUP`, `POLLERR`, `POLLNVAL`) і `poll-key` у `cargo xtask system` на всіх трьох архітектурах
- [ ] `poll`, `select`, `kqueue` і `epoll` поверх `RingSet` замість синхронних запитів по одному дескриптору, з таймерами і notification пристроїв як джерелами
- [x] Тести user space у `cargo xtask test`: програми з `userland::PROGRAMS` лежать в initrd у `bin/` (крім `hxroot` — під типовим іменем root task), кожен набір з `userland::SUITES` запускається як root task (`roottask=bin/...`) з 4 CPU на всіх трьох архітектурах після self-test ядра (`--suite kernel|user|all` або один набір за іменем, як-от `--suite hxvfs`); у профілі без `debug_syscalls` набори пропускаються з повідомленням. Кожен новий сервер і `hxlibc` додають сюди власний набір. Рядок консолі з user space виводиться одним викликом `DebugPutString` (ABI 2.7), тож рядки паралельних процесів не перемішуються посимвольно (раніше це ламало рядки, за якими xtask визначає результат)
- [ ] Консоль між кластерами: `DebugPutString` атомарний лише під локом свого кластера, з `clusters=N` рядки різних кластерів ще можуть перемішатися; потрібен окремий лок UART чи сервер консолі

### 2.2 hxroot, пам'ять і процеси
- [x] `hxroot` — root task ([опис](userland/HXROOT.md)): buddy-пул Untyped поверх capability (поділ retype'ом, звільнення `Revoke`, злиття), запуск програм з initrd у власних CSpace/VSpace групами (`hxroot.start=a,b;c`, `hxroot.quota`, `hxroot.idle`), протокол `hxroot` 1.0 (`memory`, `usage`) з квотою на процес, нагляд за кодами завершення і збоями з поверненням усієї пам'яті процесу; `hxroot-test` на всіх трьох архітектурах
- [x] Повернення пам'яті initrd у пул `hxroot`: після запуску останньої групи `Revoke` кожного Untyped з `INITRD_MEMORY` і нові корені пулу (36–48 МіБ у тестах), архів більше не використовується; `hxroot-test` на всіх трьох архітектурах
- [x] Тимчасовий доступ до пристроїв без `hxdev` ([опис](userland/CONSOLE.md#svcplatform-протокол-hxplatform-15)): `hxroot` обслуговує `/svc/platform` (`hxplatform` 1.1 — framebuffer, ECAM з MCFG чи device tree, сторінки device-пам'яті поділом device untyped, MSI, RTC і порти введення-виведення) лише для імен з маркером `!`, і `/svc/power` (`hxpower` 1.0); парсер device tree ядра винесено в `microhx_boot::fdt`; перевірено `cargo xtask system` на всіх трьох архітектурах
- [ ] Capability пристроїв (device Untyped, IrqControl, `IoPortControl`, `IoSpaceControl`) з `hxroot` у `hxdev`; конфігурація запуску з файла `hxinit` замість командного рядка ядра (тоді initrd повертатиметься після старту базових серверів, а решту файлів читатиме `hxvfs`)
- [x] Справжній `hxroot` — типовий root task: в initrd тестів він лежить під іменем `hxroot`, self-test ядра — `bin/microhx-selftest`; `cargo xtask run` і набори ядра додають `roottask=bin/microhx-selftest`, якщо командний рядок не задає власного, а набір `hxroot` стартує без `roottask=`
- [x] Дворівнева CSpace у `hxrt` ([опис](userland/HXRT.md#дворівнева-cspace)): на старті верхній CNode на 16 записів стає коренем (`TcbSetSpace`), початковий CNode — його запис 0 зі збереженими CPtr; нові CNode по 2¹² слотів додаються, коли вільних лишається два; `space::retype` для слотів другого рівня, `cnode_bits` у блоці старту; `hxrt-test` і `hxroot-test` на всіх трьох архітектурах, `root_cnode_bits` 10 (`compact`) і 16 (`--release`) на x86_64
- [ ] Більше за 2^`cnode_bits` + 15 × 4096 слотів (кеш сторінок `hxvfs`): третій рівень або більший верхній CNode, коли з'явиться перший сервер, якому цього мало
- [x] `hxmm`, перший крок ([опис](userland/HXMM.md)): сервер `/svc/mm` з протоколом `hxmm` 1.0 — `attach` VSpace клієнта, `map`/`unmap`/`protect` анонімної пам'яті (атомарні, W^X, `PROT_NONE`), квота на клієнта з таблицями сторінок, шматки по 1 МіБ з `hxroot` окремо на кожного клієнта (сеанс закривається `Revoke`), обнулення повторно використаних сторінок, повернення пам'яті мертвого клієнта; `hxmm-test` на всіх трьох архітектурах
- [x] `mmap` ([опис](userland/HXLIBC.md#пам'ять)): анонімні й приватні файлові відображення без сервера (`hxrt::pages`, процес відображає власну пам'ять), `mprotect`, `PROT_NONE`-резерви, `MAP_FIXED` у межах своїх відображень, W^X; `MAP_SHARED` через кадри tmpfs (`hxvfs` 2.2 `map_page`, відкликання при урізанні), `shm_open`/`shm_unlink`/`memfd_create`/`SHM_ANON` у `/dev/shm`, `ftruncate`/`truncate`; тести в `hxlibc-test` (зокрема спільна пам'ять між двома процесами і `SIGSEGV` на відкликаній сторінці)
- [ ] `hxmm` далі: пейджер на fault endpoint для пам'яті на вимогу і copy-on-write (`fork`), квоти пам'яті процесу від `hxproc`, повернення вільних кадрів процесу в спільний пул; `map_page` пакетом у протоколі `hxvfs` (саме відображення вже йде пакетами `CNodeMapFrames`); `MAP_SHARED` для `hxfs`
- [x] `hxproc`, перший крок ([опис](userland/HXPROC.md)): сервер `/svc/proc` з протоколом `hxproc` 1.0 — `spawn` з `/svc/initrd`, PID, батько і `getppid`, зомбі до `wait` (неблокуючий, з notification про завершення дітей), `kill`, коди виходу і збої, сироти прибираються; створення процесу винесено з `hxroot` у спільний крейт `hxspawn`; пул ASID приходить через простір імен (`!/cap/asid`), програми — з тимчасового `/svc/initrd` у `hxroot`; `hxproc-test` на всіх трьох архітектурах
- [x] `hxinit` — PID 1 ([опис](userland/HXPROC.md#hxinit)): `hxproc init=…` запускає його першим, сироти (живі й завершені) переходять до нього; `etc/hxinit.conf` з `once`/`start`/`idle`, збирання дітей і сиріт; образи програм `hxproc` читає в окремий блок великими сторінками замість купи; набір `hxinit` на всіх трьох архітектурах
- [x] Простір імен дітей `hxproc`: кожен процес отримує клієнтські імена самого `hxproc` (крім `/svc/proc` і `/cap/asid`); `hxinit` вміє `respawn` з межею швидких перезапусків; `cargo xtask system` (повторний запуск `hxsh` після `exit`) на всіх трьох архітектурах
- [x] Групи процесів і сесії ([опис](userland/HXPROC.md#групи-і-сесії)): `hxproc` 1.3 (`set_group`, `new_session`, `signal_group`, `wait_group`, `spawn_job`, право сигналити сесії для керуючого термінала), `hxvfs` 1.4 (`terminal_attach`, група переднього плану), `^C`/`^\` у `hxcon` — `SIGINT`/`SIGQUIT` групі переднього плану; у `hxlibc` `setpgid`, `setsid`, `killpg`, `kill(0/-g)`, `waitpid(0/-g)`, `tcsetpgrp`, `POSIX_SPAWN_SETPGROUP`; `hxsh` — лідер сесії, кожен `run` у своїй групі на передньому плані
- [x] `fork` ([опис](userland/HXPROC.md)): копія CSpace через `CNodeDescribe` і пакетні `CNodeCopyRange`/`CNodeMapFrames`, пам'ять — копіюванням сторінок; `vfork` як `fork`; діти, сигнали, відображення і дескриптори перевіряє `hxlibc-test fork`
- [ ] `hxproc` далі: `fork` через COW (з `hxmm`), межі пам'яті й часу для процесу (`rlimit`), перезапуск сервісів, яких надає `hxroot`
- [ ] Завантажувач ELF: PIE за замовчуванням, ASLR (стек, heap, mmap, образ), W^X, guard-сторінки стеків. У `hxroot` вже є: спільний перевірений парсер `microhx_boot::elf` (ядро теж ним користується), W^X посторінково, релокації `R_*_RELATIVE` застосовує завантажувач, RELRO лише для читання, guard-сторінки перед стеком, IPC-буфером і блоком старту; ASLR образу (з точністю до сторінки) і блоку старту, IPC-буфера та стека в `hxroot` ([опис](userland/HXROOT.md#aslr)), ASLR купи й області адрес у `hxrt` з власного seed процесу (32 байти в блоці старту, `hxrt::random` на ChaCha20 зі стиранням ключа, [опис](userland/HXRT.md#випадковість)); лишилось випадкове розміщення кожного `mmap` (з `hxmm`) і завантаження звичайних процесів у `hxproc`. Root task (його вантажить ядро) лишає RELRO записуваним
- [x] Блок старту дочірнього процесу для `hxrt` (`hxabi::start::StartInfo`, розділ `start` у зліпку): CSpace, VSpace, TCB, SchedContext, Untyped з розмірами, `SchedControl`, пріоритет, `exit` і `parent`, argv; `hxrt` розрізняє його і `BootInfo` за магією, повернення з `main` надсилає код у `exit`
- [x] Оточення: блок старту 2.1 (оточення одразу за аргументами, сумісно з 2.0), `hxproc` 1.4 `stage`/`spawn_staged` (аргументи й оточення частинами, до 3352 байтів замість 512), у `hxlibc` `environ`, `getenv`/`setenv`/`unsetenv`/`putenv`/`clearenv`, `envp` у `posix_spawn`, пошук за `PATH` у `posix_spawnp`
- [x] `ARG_MAX` понад 3352 байти: блок старту на кілька сторінок
- [x] Швидше читання образів ([опис](userland/HXPROC.md#читання-образу)): вікна `Bulk` на 64 КіБ зі сторінок сервера — `hxvfs` 1.8 (`window_page`, `read_window_at`; вікно на дескриптор, `Revoke` при закритті, обнулення при повторному використанні, межа пулу з `Busy`) і `hxinitrd` 2.1 (initfs `hxvfs` читає initrd вікном); `hxproc` читає образ вікном, а без нього — шматками; запуск процесу в QEMU швидший приблизно в 10 разів, `cargo xtask system` на riscv64 — 39 с замість 112; тест `windows` у `hxvfs-test` на всіх трьох архітектурах
- [x] Пул пам'яті `hxproc` — buddy поверх Untyped ([опис](userland/HXPROC.md#пам'ять)): шматки по 8 МіБ від `hxroot` діляться retype'ом навпіл і зливаються назад, коли обидві половини вільні. Раніше звільнені блоки кешувались лише під точний розмір і не поверталися, тож після багатьох запусків різних програм квоту `hxroot` (128 МіБ) було вичерпано вільними блоками
- [x] Образ програми в `hxproc` готується лише малими сторінками: велика сторінка 2 МіБ на повторно виданій адресі натрапляла на таблицю сторінок від попередніх малих (`DeleteFirst`), і образи понад 2 МіБ (`hxstd-test` на riscv64) не запускались
- [ ] Великі сторінки купи `hxrt` в окремих Untyped: купа з великими сторінками зсуває водяний знак retype і фрагментує Untyped процесу. Ріст пам'яті через `hxproc` `memory` уже є (розділ 3.1), лишилося розміщення великих сторінок окремо від малих
- [x] Сигнали, перший крок ([опис](userland/HXLIBC.md#сигнали)): `hxproc` 1.2 маршрутизує (`signal`, `receive_signals`, `take_signals`, `terminate`, `SIGCHLD`, дії за замовчуванням для процесів без обробників); у `hxlibc` — потік сигналів, доставка через `TcbRedirect` на трамплін для кожної архітектури зі збереженням регістрів FP, sigreturn через `TcbWriteRegisters`, маски, `sigaction` (`SA_SIGINFO`, `SA_RESTART`, `SA_RESETHAND`, `SA_NODEFER`), `sigsuspend`, `pause`, `alarm`, `EINTR`/`SA_RESTART` у `waitpid` і `nanosleep`, `SIGPIPE`, `abort` через `SIGABRT`; критичні секції `hxrt::signal::defer` у `Mutex` і викликах серверів; `Wait` у `Mutex` повторюється після переривання
- [x] Зупинка й керування завданнями ([опис](userland/HXPROC.md#сигнали)): `hxproc` 1.7 (`report_stop`, `wait_event` зі звітами про зупинку й продовження, `SIGCHLD` батькові, сигнали зупинки й `SIGCONT` знімають одне одного і чекають у масці, поки процес не зареєструється); у `hxlibc` потік сигналів стартує з програмою, `SIG_DFL` для `SIGSTOP`/`SIGTSTP`/`SIGTTIN`/`SIGTTOU` зупиняє процес до `SIGCONT`, `waitpid` з `WUNTRACED`/`WCONTINUED`, `WIFSTOPPED`/`WSTOPSIG`/`WIFCONTINUED`; `^Z` у `hxcon` — `SIGTSTP` групі переднього плану; у тимчасовому `hxsh` — `jobs`, `fg`, `bg`; тести в `hxlibc-test` і `cargo xtask system` на всіх трьох архітектурах
- [x] `exec` ([опис](userland/HXPROC.md#сигнали)): `hxproc exec_staged` замінює образ у тому самому PID (PID, батько, група, сесія, діти лишаються; stdio і каталог переносяться в новий файловий сеанс), у `hxlibc` `execve`, `execv`, `execvp`, `execvpe`, `execl`, `execlp`, `execle`; помилка лишає старий образ працювати
- [x] Керування завданнями далі ([опис](userland/HXPROC.md#сигнали)): виклик ядра `TcbSetHeld` (ABI 2.11) — утриманий потік не планується, але не втрачає IPC; потік сигналів `hxlibc` утримує всі потоки процесу, `hxproc` — головний потік процесу без `hxlibc` (сигнали із завершенням чекають до `SIGCONT`); `SA_NOCLDSTOP` (`report_child_stops`); осиротілі групи не зупиняються `SIGTSTP`/`SIGTTIN`/`SIGTTOU` і отримують `SIGHUP`+`SIGCONT`, коли стають осиротілими з зупиненим членом; `SIGTTIN`/`SIGTTOU` для фонових груп перевіряє `hxlibc` (`read`, `write` з `TOSTOP`, `tcsetattr`/`tcflush`/`tcdrain`/`tcsetpgrp`); дескриптори понад 2 успадковуються в `posix_spawn` і `exec` (`stage_file`/`take_file`, ім'я `/proc/files`), дії `posix_spawn` бачать і `FD_CLOEXEC`; `CommandExt::exec` у `std` (`chroot` — `Unsupported`); `hxsh fg` віддає термінал до `SIGCONT`. Відхилення від плану: `SIGTTIN`/`SIGTTOU` надсилає не `hxcon` (він бачить лише дескриптор, а не процес), а `hxlibc` перед зверненням до термінала. Тести: self-test ядра, `hxproc-test`, `hxlibc-test`, `hxstd-test` на всіх трьох архітектурах
- [x] `chroot` ([опис](userland/HXVFS.md#корінь-і-видимість-chroot-unveil-pledge)): корінь належить сеансу `hxvfs`, `..` і абсолютні шляхи не виходять вище, діти успадковують; `hxlibc-test chroot`
- [ ] Керування завданнями: запит «сесія групи» до `hxproc` для перевірки фонової групи, коли лідер групи переднього плану вже завершився; зупинка всіх потоків процесу без `hxlibc` (`hxproc` знає лише головний); стан `O_NONBLOCK`/`O_APPEND` для успадкованих 0–2 (зараз вгадується)
- [ ] Разовий збій у `cargo xtask system` (x86_64, KVM, 2026-12-08): після `^Z`, `fg` і `^C` статус був 139 (`SIGSEGV`) замість 130, повтор не відтворився. `hxproc` тепер друкує адресу й `pc` збою процесу (`hxproc: [pid] fault …`), щоб наступного разу знайти причину. Повторився 2026-12-12 на riscv64 (TCG) одразу після `^C` для `hxlibc-test spin`, причому `hxproc` збою не надрукував — отже, статус 11 прийшов не з fault-повідомлення головного потоку; наступний прогін пройшов
- [x] Відправник сигналу: `si_pid`, `si_uid`, `SI_USER`/`SI_KERNEL` і `CLD_*` зі `si_status` для `SIGCHLD` ([опис](userland/HXLIBC.md#сигнали)), `hxproc` 2.5 `take_signal`; тест у `hxlibc-test`
- [x] Сигнали: `sigqueue` зі значенням через `hxproc` (`queue_signal`), доставка в будь-який потік, що не блокує сигнал, `pthread_kill` іншому потоку, переривання запитів до серверів, обробники збоїв (`SIGSEGV`, `SIGFPE`…); `hxlibc-test signals,faults,interrupted`
- [ ] Сигнали далі: повний стан FP в обробнику (AVX, SVE, RVV)
- [x] Втрата векторних регістрів після обробника сигналу під QEMU TCG (2026-12-28): TCG не викликає `#NM` на `XSAVE` за `CR0.TS`, під TCG ядро типово перемикає FPU `eager` ([опис](microhx/ARCHITECTURE.md)); 300 повторів перевірки без збоїв (було близько 25 збоїв)
- [ ] CI на push виконує лише `check`, `model` і `xtask test` (debug, release, hxboot); повний набір із системними тестами перенесено у `full.yml`, що запускається вручну (2026-12-28, рішення власника: надто довго). Зеленим він ще не був: на 2026-12-28 падають `system --arch riscv64` (причину не досліджено) і `system --arch aarch64` на кроці `swap` під TCG (бюджет піднято до 10 хвилин, прогоном не перевірено)
- [ ] Нестабільні перевірки (TCG, 2026-12-28): `held SIGTERM ends the continued child` у `hxlibc-test` — один раз локально, причину не знайдено. Виправлені того ж дня: у xtask відпускання кнопки обганяло рух (перетягування, зміна розміру, клацання) і частота тону зсувалась на розривах запису; `hxsh` віддавав термінал уже запущеній програмі, тож `su -c` міг зупинитися `SIGTTOU` — тепер оболонка її продовжує
- [x] Динамічне завантаження ([опис](userland/HXLIBC.md#динамічне-завантаження)): `dlopen`/`dlsym`/`dlclose`/`dladdr`/`dlerror` у самій `hxlibc` (як у musl), релокації трьох архітектур і `DT_RELR`, `DT_GNU_HASH`/`DT_HASH`, `DT_NEEDED`, RELRO, BIND_NOW, W^X, конструктори й деструктори, символи програми через `--export-dynamic` (C-символи `libc.a` тепер мають видимість `default`); тест `dynamic loading` у `hxlibc-test` з `plugin.so`. Відхилення від плану: замість окремого `hxld.so` завантажувач живе в libc статичної програми — так не потрібні `PT_INTERP`, спільна `libc.so` і друга копія стану libc, а модулі (Python, Mesa ICD) уже можна вантажити
- [ ] Динамічне завантаження далі: TLS у спільних об'єктах, IFUNC, `dl_iterate_phdr` для завантажених об'єктів (розмотування C++), вивантаження в `dlclose`; динамічно зібрані програми зі спільною `libc.so` і `PT_INTERP`; на riscv64 віддалений `fence.i` для потоків процесу, що вже виконуються на інших hart'ах під час `dlopen`
- [ ] Ресурсні межі через MicroHX: квота пам'яті — Untyped, квота CPU — SchedContext (бюджет і період)
- [x] Резерв пам'яті процесів для суперкористувача й межа процесів на користувача ([опис](userland/HXPROC.md#межі-й-пріоритети)): одна програма не може забрати все й не дати увійти, щоб її зупинити
- [x] Підкачка `hxswap` ([опис](userland/HXSWAP.md)): починається лише за критичної нестачі пам'яті; стиснення, шифрування
  ключем одного запуску, розділ на диску; `swapinfo`, `swapctl create`; `hxlibc-test swap` і `installed --first-start` на x86_64
- [ ] Межа tmpfs на користувача (3/4 місця й файлів `/tmp`, `/dev/shm`): код і крок у `cargo xtask system` є, прогону ще не було
- [ ] Підкачка далі: перевірка на aarch64, `mmap` і програми без `hxlibc`, межа на користувача, перезапуск `hxswap`
  без втрати програм, повідомлення замість опитування
- [ ] Нестача пам'яті: політика OOM (кого завершують)
- [ ] Повернення пам'яті: купа `hxrt` лише повторно використовує звільнені сторінки, а фрейми не повертаються в Untyped (немає revoke); потрібне звільнення великих простоїв купи через `hxmm` (разом із пунктом «Ріст пам'яті для всіх програм» у розділі 3.1)
- [ ] Налагодження процесів: `ptrace`-еквівалент через `hxproc` (регістри і пам'ять чужого процесу лише з правом на нього), core dumps, порт lldb
- [x] Об'єкти синхронізації між процесами (`PTHREAD_PROCESS_SHARED`, `sem_open`, `sem_init(.., 1, ..)`): місце очікування — файл і зсув у `hxvfs` (`sleep`/`wake`/`leave`)
- [x] Падіння базового сервера ([опис](userland/HXROOT.md#життєво-важливі-сервери)): `hxroot.vital=` — друк причини й контрольоване перезавантаження замість зависання; набір `hxroot-vital`
- [ ] Відновлення стану базового сервера без перезавантаження

### 2.3 Пристрої і драйвери
- [x] `hxdev` — менеджер пристроїв ([опис](userland/HXDEV.md)): перелік PCI (ECAM), драйверу — лише MMIO та IRQ пристроїв його класу, без запису в конфігураційний простір і таблицю MSI-X; перевірка `hxdev-probe` у `cargo xtask system` на трьох архітектурах
- [x] `IoSpace` кожному драйверу ([опис](userland/HXDEV.md#dma-через-iommu)): `hxdev` під'єднує пристрій, `hxdriver` відображає лише сторінки DMA драйвера, virtio погоджує `ACCESS_PLATFORM`; `cargo xtask system` з IOMMU на x86_64 (VT-d) і aarch64 (SMMUv3)
- [ ] `IoSpace` драйверів на riscv64 у повній системі: EDK2 прибирає вузол `riscv,iommu` з дерева пристроїв
- [x] IOMMU для пристроїв за мостами (2026-12-28, ABI 3.0): `MAX_IO_DEVICES` 256 → 4096 (16 шин PCI; повний простір 65536 коштував би до 4 МіБ суцільної пам'яті на таблицю SMMUv3 і третій рівень таблиць на RISC-V); `cargo xtask system --arch x86_64 --net e1000e` проходить
- [ ] IOMMU далі: перевірка на справжньому залізі, тоді прибрати `iommu=off` з ISO
- [ ] `hxdev`: дерево пристроїв з ACPI і device tree
- [ ] Перезапуск драйвера без перезапуску системи
- [x] virtio-input (клавіатура) по PCI — драйвер `hxinput` у власному процесі ([опис](userland/CONSOLE.md#hxinput--virtio-input)): спільна бібліотека `hxdriver` (MMIO з `/svc/platform`, PCI, MSI-X), сучасний virtio-PCI транспорт, MSI-X через `IrqControlGetMsi` (LAPIC, GICv3 ITS, IMSIC), без MSI — опитування таймером 100 Гц; `cargo xtask system` на всіх трьох архітектурах
- [x] virtio-input для миші і планшета: `hxinput` обслуговує всі virtio-input пристрої (клавіатура, миша, планшет за бітами `EV_REL`/`EV_ABS` і `ABS_INFO`), протокол `hxinput` 1.1 з окремим потоком вказівника ([опис](userland/CONSOLE.md#hxinput--virtio-input)); `cargo xtask system` надсилає рух, клік і колесо через QMP на всіх трьох архітектурах
- [x] virtio-blk (2026-12-22, [опис](userland/HXFS.md#hxblk-протокол-10)): `hxblk` у власному процесі, `/svc/blk`, спільне вікно 64 КіБ, MSI-X, `flush`; один запит за раз
- [x] MSI-X для пристроїв, якими користувалася прошивка (виправлено 2026-12-24): таблиця програмувалася до ввімкнення пам'яті пристрою, яку UEFI вимикає після себе, тож `hxblk` на aarch64 не отримував жодного переривання і запит, що не встиг завершитися до першого опиту, чекав 30 с на таймер. Тепер пам'ять вмикається першою, а запис таблиці перевіряється зчитуванням
- [ ] `hxblk` далі: черга з кількома запитами, discard, кілька клієнтів з окремими вікнами, окремий процес на пристрій
- [ ] virtio далі: console, rng (уже є: blk — `hxblk`, input — `hxinput`, gpu 2D — `hxgpu`, net — `hxnet`, sound — `hxaudio`)
- [ ] Драйвери поза першою шиною PCI (мости, пошук по всіх шинах у `hxdev`)
- [x] Диски AHCI і NVMe у `hxblk` (спільний трейт диска з virtio, `cargo xtask system --disk sata|nvme`; x86_64 — на `virt` інших архітектур їх немає)
- [ ] Блокові пристрої далі: таблиця розділів MBR (GPT `hxfs` уже читає); розділи як окремі пристрої в devfs
- [x] USB-ввід: `hxusb` (xHCI у власному процесі, потік на контролер), `hxhid` (розбір дескрипторів HID з
  жорсткими межами, fuzz-тести; boot protocol як запасний шлях), `hxinputfeed` 1.0 і концентратор у `hxinput`
  (стан окремо для кожного джерела, відпускання всього при від'єднанні, автоповтор), ізоляція збоїв
  пристрою (тайм-аути, відновлення кінцевої точки, повторний перелік, ігнорування порту після трьох спроб),
  гаряче підключення ([опис](userland/USB.md)); `cargo xtask system` на всіх трьох архітектурах вставляє й
  виймає `usb-kbd` і `usb-mouse` через QMP, друкує на USB-клавіатурі й перевіряє відпускання кнопки при
  від'єднанні
- [x] USB-ввід на старих ПК без xHCI: EHCI у `hxusb`, логіка в `hxusbhost` ([опис](userland/USB.md)), `cargo xtask system
  --usb ehci` на x86_64 (на `virt` інших архітектур EHCI немає)
- [ ] EHCI: концентратори й Transaction Translator написано й перевірено на моделі контролера, на справжній платі (H61)
  ще ні
- [x] OHCI у `hxusb` (`cargo xtask system --usb ohci`)
- [ ] USB далі: концентратори за xHCI (у тому числі вбудовані в клавіатури й монітори), UHCI, кілька переривників і MSI-X векторів,
  перевірка на реальних контролерах (Intel, AMD, ASMedia, VIA) і дешевих пристроях, mass storage, ізохронні
  передачі (аудіо) — пізніше
- [x] Ввід: PS/2 клавіатура і миша (лише x86_64 — інші архітектури контролера 8042 не мають; `cargo xtask system --ps2`)
- [ ] Перезапуск драйвера вводу: `hxroot` перезапускає впалий `hxusb`/`hxinput`, а концентратор
  від'єднує джерела клієнта, що зник (зараз джерела живуть, доки клієнт не викличе `detach`)
- [x] Межі `hxroot` для кожного клієнта `/svc/platform` ([опис](userland/CONSOLE.md#svcplatform-протокол-hxplatform-15)): 1024 сторінки пристроїв, 16 MSI, 16 діапазонів портів, далі `Quota`; MSI й порти в плані не згадувалися, але один драйвер міг забрати всі вектори. Тест `hxroot-test hoard`
- [ ] MSI драйвера, що завершився, `hxroot` не повертає (слот і вектор лишаються зайняті) — разом із перезапуском драйверів
- [ ] UART-драйвер у user space (ядро лишає консоль лише для паніки і налагодження)
- [ ] `hxacpi` — інтерпретатор AML у user space: вимкнення (`\_S5`), маршрутизація INTx (`_PRT`), кнопка живлення, батарея, температура, пристрої поза PCI
- [ ] Реальне залізо: перевірити драйвери Intel і Realtek (розділ 7) на справжніх картах, простий графічний режим Intel, тачпад I2C-HID; перевірка на реальних ПК, а не лише в QEMU

### 2.4 Файлові системи
- [x] `hxvfs`, перший крок ([опис](userland/HXVFS.md)): сервер `/svc/vfs` з протоколом `hxvfs` 1.0 — дерево монтування (initrd лише для читання в `/`, tmpfs у `/tmp`), обхід шляхів з `.`/`..` і межами монтування, `openat`-сімейство (`open`, `stat_at`, `make_dir`, `remove`, `rename` між дескрипторами каталогів), `read`/`write`/`pread`/`pwrite`/`seek`/`truncate`/`read_dir`/`fs_stat`; відкритий файл — бейджована capability на endpoint `hxvfs` з поколінням, `duplicate` зі спільною позицією, `close` через `Revoke`; сеанс з токеном життя клієнта, дескриптори мертвого процесу закриваються (пробна `CNodeCopy`); трейт `FileSystem` для нових ФС; `hxsh` працює з файлами через `hxvfs` (`ls`, `cat`, `cd`, `pwd`, `mkdir`, `rm`, `mv`, `echo > файл`); `hxvfs-test` і `cargo xtask system` на всіх трьох архітектурах
- [x] Квоти `hxvfs` на користувача ([опис](userland/HXVFS.md#частки-користувачів)): дескриптори, блокування, місця очікування, стежі й псевдотермінали — один звичайний користувач займає не більше чверті таблиці; `hxlibc-test shares`
- [ ] `hxvfs` далі: кеш сторінок спільно з `hxmm`, пакетний `read_dir` через кільця, монтування з конфігурації `hxinit`, квоти tmpfs на користувача
- [x] Файловий дескриптор у hxlibc = capability на об'єкт сервера ФС + локальний стан ([опис](userland/HXLIBC.md#дескриптори)): таблиця номерів у `hxlibc` поверх `hxvfs` (`dup`, `dup2`, `fcntl`, `F_GETFD`/`F_SETFD`), `O_CLOEXEC`/`FD_CLOEXEC` (зокрема для `posix_spawn` і `exec`), передача між процесами — `SCM_RIGHTS` у сокетах `AF_UNIX` (пункт 2.5) і успадкування дітьми; тести в `hxlibc-test` на трьох архітектурах (пункт додано до позначених 2026-12-17 — усе вже було зроблено кроками 1–5 `hxlibc`)
- [x] tmpfs ([опис](userland/HXVFS.md#файлові-системи)): сторінки по 4 КіБ з дірками, квоти сторінок і вузлів до виділення, атомарний запис, видалений відкритий вузол живе до закриття; у `hxvfs` на `/tmp`
- [x] `O_NONBLOCK` ([опис](userland/HXVFS.md#неблокувальний-ввід-вивід)): `hxvfs` 1.7 `read_now`/`write_now` і помилка `WouldBlock` (`EAGAIN`); прапорець живе в статусі дескриптора `hxlibc` (`open`, `F_SETFL`, `FIONBIO`), а не в описі файлу сервера, бо термінал `hxcon` — один спільний опис; канали й термінал, тест `nonblocking` у `hxlibc-test` і `EAGAIN` термінала в `poll-key`
- [ ] `O_NONBLOCK` за POSIX — властивість опису відкритого файлу (спільна для `dup` і дітей), а зараз — лише дескриптора в процесі; перенести в `hxvfs`, коли `hxcon` матиме окремі описи на кожне відкриття
- [x] Канали і перші пристрої ([опис](userland/HXVFS.md#канали)): `hxvfs pipe` (1.1) з буфером 16 КіБ, блокуючі `read`/`write` через відкладені відповіді, атомарний запис до 768 байтів, кінець файлу і `BrokenPipe`; devfs з `/dev/null` і `/dev/zero`; конвеєри `run a | b | c` у `hxsh`; `hxvfs-test` і `cargo xtask system` на всіх трьох архітектурах
- [x] Мертвий читач не забирає даних ([опис](userland/HXVFS.md#черги-очікування)): черга `hxproto::waiters` питає ядро, чи Reply ще чекають; канали, pty, лічильники, сокети, мережа, звук; `hxlibc-test readers`
- [x] `/dev/full`; псевдоніми `/dev/stdin`, `/dev/stdout`, `/dev/stderr`, `/dev/fd/N` і керуючий термінал `/dev/tty` ([опис](userland/HXLIBC.md#epoll-signalfd-і-псевдоніми-dev)); `hxlibc-test aliases`
- [ ] devfs далі: блокові пристрої, FAT32 (ESP), FIFO на `hxfs` (новий вид вузла — зміна формату на диску)
- [x] `select` поверх `poll` ([опис](userland/HXLIBC.md#потоки-і-futex))
- [x] `kqueue` у `hxlibc`, перший крок ([опис](userland/HXLIBC.md#kqueue)): `EVFILT_READ`/`WRITE`/`TIMER`/`SIGNAL`/`USER`, `EV_ONESHOT`/`CLEAR`/`DISPATCH`/`RECEIPT`, пробудження з іншого потоку; тест у `hxlibc-test` на трьох архітектурах
- [x] `kqueue`: `EVFILT_PROC`, `EVFILT_VNODE` (`node_events` у `hxvfs`), `EVFILT_SIGNAL` рахує й проігноровані сигнали, черга в `poll` і в іншій черзі, справедливий порядок, коли подій більше за місце, `kqueue1`/`kqueuex`; `hxlibc-test events`
- [ ] `kqueue` далі: перехід на кільця `RingSet`
- [x] `NOTE_ABSTIME` для `EVFILT_TIMER` (абсолютний час `CLOCK_REALTIME` в одиницях `NOTE_*SECONDS`), `pselect` і `ppoll` ([опис](userland/HXLIBC.md#poll-і-неблокувальний-ввід-вивід)): маска сигналів змінюється на час очікування й відновлюється, сигнал, що прийшов між зміною маски і сном, будить потік (обробник сигналу будить паркувальник потоку, що чекає з маскою), тож `EINTR` не губиться; тести `masked_waits` і `event_queues` у `hxlibc-test`
- [x] `hxlibc` читає вікном ([опис](userland/HXLIBC.md#дескриптори)): `hxvfs` 1.9 `read_window` (з позиції опису, спільної для `dup`), межа два вікна на сеанс і 16 на сервер; великий `read` і новий `pread` ідуть вікном (до 64 КіБ за виклик), з відмовою — шматками; `pwrite`; тест великих читань у `hxlibc-test` і межа сеансу в `hxvfs-test` на всіх трьох архітектурах
- [x] Великий запис вікном ([опис](userland/HXVFS.md#вікна-для-великих-читань-і-записів)): `write_window`/`write_window_at`, сервер один раз копіює дані до перевірки; `write`/`pwrite` на 64 КіБ — один виклик замість 86; вікно беруть лише після 16 КіБ передач; `hxvfs-test windows`
- [ ] `readv`/`preadv`/`writev` вікном
- [x] Основна дискова ФС `hxfs`, перший крок (2026-12-22, розділ 9, [опис](userland/HXFS.md)): сервер `/svc/fs`, монтування в `/mnt`, `sync(2)` через `hxvfs` 2.8 `sync_all`, утиліти `df` і `sync`
- [ ] Диск у `hxvfs` далі: `mmap` файлів `hxfs`, монтування за конфігурацією (`/etc/fstab`), відкладені відповіді — зараз `hxvfs` однопотоковий і чекає на диск, тож повільний диск затримує всі ФС
- [ ] Постійні `/home`, `/var` і `/etc` на томі `hxfs` (зараз вони живуть у RAM до перезавантаження)
- [ ] ISO 9660 лише для читання: Rock Ridge (POSIX-права, символьні посилання, довгі імена), Joliet, El Torito; UDF — пізніше
- [ ] Монтування файлу-образу як пристрою (`mdconfig`, як у FreeBSD): `.iso`, образи `hxfs`
- [x] Об'єднана ФС (`unionfs`) з верхнім шаром у RAM ([опис](userland/HXVFS.md#union-корінь))
- [ ] Верхній шар `unionfs` на диску
- [ ] Приводи CD/DVD: ATAPI через AHCI, virtio-scsi, USB mass storage
- [x] `sysctl` (BSD) замість `/proc` як основний інтерфейс до стану системи ([опис](userland/HXLIBC.md)), лише читання: `hw.model` (назва процесора: `cpuid` на x86_64, device tree на aarch64/riscv64, визначає `hxroot` 1.1), `hw.physmem`/`usermem`/`realmem`, `vm.stats.vm.v_page_count`/`v_free_count`, `kern.cp_time(s)`, `kern.proc.all`/`proc`/`pid` зі `struct kinfo_proc` (`<sys/user.h>`), лічильники байтів у `getifaddrs` (`struct if_data`); утиліта `sysctl` (`-a`, `-n`) у `hxutils`; тести в `hxlibc-test` і `cargo xtask system`
- [x] `sysctl`: `kern.proc.args`, час процесора всіх потоків процесу, `vm.loadavg`, `getloadavg`; повна таблиця `sysconf`/`confstr`
- [ ] `sysctl` далі: запис (`kern.hostname`, межі), `kern.proc.env`; `procfs` — опційно для сумісності

### 2.5 Консоль і термінали
- [x] `hxcon`, перший крок ([опис](userland/CONSOLE.md#hxcon--консоль)): framebuffer з hxboot через `/svc/platform`, сітка тієї ж геометрії, що й екран паніки (font8x8, 80 колонок), перемальовування лише змінених клітинок, курсор, підмножина VT100/ANSI (рух курсора, стирання, 16 кольорів), розкладка US з Shift/Caps/Ctrl і стрілками, протокол `hxcon` 1.0 (`write`, неблокуючий `read`, `notify`, `size`), вивід дублюється в журнал ядра; `cargo xtask system` на всіх трьох архітектурах
- [x] `hxcon`, шрифти і швидкість ([опис](userland/CONSOLE.md#hxcon--консоль)): Terminus (OFL) у PSF2 з кирилицею і таблицею Unicode в крейті `hxfont` (генератор `cargo xtask font`), вибір розміру під екран (16×32 на 1280×800), UTF-8 у терміналі, тіньовий буфер із копіюванням лише змінених рядків, прокрутка зсувом, потік малювання до ~60 кадрів/с, framebuffer з write-combining (ABI 2.9, self-test «write-combining mapping»); `cargo xtask system` читає екран шрифтом hxfont і перевіряє український рядок на всіх трьох архітектурах
- [x] `hxcon`: палітра xterm на 256 кольорів (`38;5`/`48;5`) і truecolor (`38;2`/`48;2`, наближення до 256), до 16 параметрів SGR, жирний підсвічує лише базові 8 кольорів ([опис](userland/CONSOLE.md#hxcon--консоль)); перевірено `hxtop` у `cargo xtask system`
- [ ] `hxcon` далі: virtio-gpu (через `hxgpu`), кілька віртуальних терміналів (Alt+F1..F6), повніший VT100/xterm (області прокрутки, вставка і видалення рядків, миша через `hxinput`), введення кирилиці (розкладки)
- [x] Миша в терміналі Nook, як у xterm ([опис](userland/NOOK.md#термінал)): режими `?1000`/`?1002`/`?1003`, кодування SGR `?1006` і класичне, колесо 64/65, Ctrl, Shift обходить звіти, стрілка над текстом під час звітів, колесо як ↑/↓ в альтернативному екрані без звітів; `SIGWINCH` і `TIOCGWINSZ` при зміні розміру вікна; тест `mouse_is_reported_only_when_tracking` у `nook-ui-framework`
- [ ] Розкладки в текстовій консолі `hxcon`: вивід UTF-8 уже є, введення лише ASCII (у Nook розкладки працюють, див. розділ про `hxkeymap`)
- [x] TTY `termios` ([опис](userland/CONSOLE.md#hxcon--консоль)): `hxvfs` 1.3 `terminal_get`/`terminal_set`/`terminal_size` (поля й прапорці як у FreeBSD), дисципліна `hxcon` за `termios` (канонічний і сирий режими, `VMIN`, `ECHO*`, `ICRNL`/`INLCR`/`IGNCR`/`ISTRIP`, `ONLCR`), у `hxlibc` — `tcgetattr`/`tcsetattr`/`tcflush`/`tcgetwinsize`/`cfmakeraw`/`isatty`/`ioctl(TIOCGWINSZ)`; сирий ввід перевіряє `cargo xtask system`
- [x] TTY: `VTIME`, `SIGHUP` при завершенні лідера сесії, перевірка capability з `terminal_attach` (`CNodeSameObject`), `VWERASE`/`VLNEXT`/`IXON`
- [ ] TTY далі: пакетний режим pty
- [x] `cargo xtask run` на x86_64 сам вмикає KVM, коли `/dev/kvm` доступний для запису (`--tcg` лишає емуляцію): під TCG система була в десятки разів повільнішою, що власник бачив як «гальмування». У debug-збірці крейти, що малюють пікселі (`hxdraw`, `hxfont`, `nook-ui-framework`, `hxdisplay`), збираються з `opt-level = 3`
- [ ] `cargo xtask run` відкриває вікно QEMU з графічною консоллю, serial-лог іде в термінал (`-serial mon:stdio`), `--nographic` повертає консольний режим, `cargo xtask test` лишається без графіки. Зроблено: `run` без `roottask=` запускає систему через hxboot (GOP на x86_64, `ramfb` на aarch64/riscv64) з `virtio-keyboard-pci`, а на aarch64/riscv64 ще з `qemu-xhci` і `usb-kbd`: edk2 там не має драйвера virtio-input і PS/2, тож без USB-клавіатури меню hxboot у вікні не реагувало на клавіші (`cargo xtask system` тепер натискає ↓, ↑ і Enter у меню з таймаутом 30 с і без USB-клавіатури падає); той самий шлях без вікна перевіряє `cargo xtask system`, а саме вікно ще має підтвердити власник. virtio-gpu — разом з драйвером virtio-gpu
- [x] Initrd без DWARF: xtask кладе в initrd копії програм після `llvm-objcopy --strip-debug` (повні — у `target/<таргет>/debug` для gdb); debug-образи впали з 7–13 МБ до менш ніж 1 МБ, а initrd на riscv64 (135 МБ з трьома новими програмами) перестав вичерпувати пам'ять ядра при копіюванні
- [x] Перший зліпок системи ([опис](userland/CONSOLE.md)): hxboot → MicroHX → `hxroot` → `hxcon`, `hxinput`, `hxproc` → `hxinit` → `hxsh` (вбудовані `help`, `echo`, `clear`, `uname`, `uptime`, `ls`, `cat`, `run`, `poweroff`, `reboot`, `exit`; історія і редагування рядка); `cargo xtask system` друкує команди через `sendkey` монітора QEMU і перевіряє відповіді в журналі та на знімку екрана — на всіх трьох архітектурах
- [x] Стандартні потоки для програм, запущених з `hxsh` ([опис](userland/HXPROC.md#протокол-hxproc-11)): `hxproc` 1.1 `spawn_io` кладе до трьох capability в простір імен дитини як `/fd/0..2`; потік — будь-яка capability з протоколом `hxvfs` (файл чи потік термінала `hxcon` 1.1 `terminal()`, `KIND_CHARACTER`); `hxsh run` дає дитині екран, а з `> файл`/`>> файл` — дескриптор файлу; набір `hxproc` і `cargo xtask system` на всіх трьох архітектурах
- [x] stdin з термінала ([опис](userland/CONSOLE.md#hxcon--консоль)): читання з потоку `hxcon` блокує клієнта відкладеною відповіддю до готового рядка; канонічна дисципліна рядка (луна, Backspace, `^U`, Enter, `^D` — кінець файлу, `^C` — кінець файлу до появи сигналів); `hxsh run` дає дитині `/fd/0`; `cargo xtask system` на всіх трьох архітектурах
- [x] Дескриптори дитини живуть з дитиною ([опис](userland/HXVFS.md#дескриптори-як-capability)): `hxvfs` 1.2 `claim` переносить отриманий дескриптор у сеанс процесу (`hxcrt` робить це на старті), `hxproc` викликає `hxvfs reap` після кожного завершеного процесу, тож кінець файлу в каналі приходить, щойно пишуча дитина завершилась; `hxvfs-test` і `hxlibc-test` на всіх трьох архітектурах
- [x] Передача дескрипторів між довільними процесами через `SCM_RIGHTS` у сокетах `AF_UNIX` (`hxvfs` 2.4)
- [ ] Сервери на `hxrt` без `hxcrt` не роблять `claim` (програми на `std` і C — `hxsh`, `hxutils`, Nook — уже роблять через `hxlibc`)
- [x] Ввід із serial-консолі для `--nographic` і машин без клавіатури: `hxcon` опитує UART ядра через `DebugConsoleRead` (ABI 2.22) замість окремого драйвера — UART лишається в ядра для паніки й журналу; перевірка `cargo xtask installed --arch aarch64 --serial`
- [ ] Переривання UART замість опитування раз на 40 мс
- [x] Вивід кількох процесів у консоль налагодження більше не перемішується посимвольно: рядок іде одним `DebugPutString` (ABI 2.7, розділ 2.1); перемішування між кластерами — окремий пункт 2.1
- [x] Журнал у вікні: `hxcon` окремим потоком читає кільце журналу ядра (`DebugLogRead`, з позиції 0, опитування раз на 50 мс) і виводить його в термінал, тож повідомлення ядра і серверів від початку завантаження видно на екрані, а не лише в serial; власний вивід термінала `hxcon` дублює в serial з `DEBUG_STRING_UNLOGGED`, щоб не показати його двічі. Опитування замінить notification від ядра чи `hxlog` (5.2)
- [x] Перевірка консолі: `cargo xtask system` знімає framebuffer через монітор QEMU (`screendump`), читає текст назад шрифтом консолі і перевіряє введений рядок і відповідь на ньому

### 2.6 Час
- [x] `hxtime`, перший крок ([опис](userland/HXTIME.md)): сервер `/svc/time` читає RTC на старті (CMOS з FADT-прапорцем і регістром століття, PL031, goldfish — адресу дає `hxplatform` 1.1 `rtc()`, порти CMOS — `io_ports`) з перевіркою значень, а якщо RTC забрала прошивка (edk2 на aarch64) — час з EFI `GetTime`, який hxboot передає в блоці завантаження (запис `WALL_CLOCK`, ABI 2.8), і віддає зсув лічильника відносно UTC (протокол `hxtime` 1.0 `clock()`); без RTC час іде від епохи; `hxrt::time` — монотонний час без syscall, календар, сон на об'єкті `Timer` з пулом таймерів; `cargo xtask system` перевіряє джерело на кожній архітектурі
- [x] `settimeofday`/`clock_settime` лише для `root`: зсув у спільній сторінці з лічильником версії доходить до запущених процесів
- [ ] `hxtime` далі: `adjtime` (плавне підведення); час прошивки на riscv64 (edk2 `virt` дає сталу дату збирання) — RTC з AML (`hxacpi`) або збережений час, коли немає device tree; точність до частин секунди (очікування на зміну секунди RTC без затримки старту); корекція дрейфу лічильника
- [x] Час процесора ([опис](userland/HXLIBC.md#для-python-і-fastfetch)): `clock()`, `CLOCK_PROCESS_CPUTIME_ID`, `CLOCK_THREAD_CPUTIME_ID`, `getrusage`, `times` — накопичення `SchedContextConsumed` на потік у `hxrt::cputime` і сума по процесу разом із завершеними потоками; тести в `hxlibc-test` (пункт закрито ще кроком 4 `hxlibc`, позначено 2026-12-17). Час дітей (`RUSAGE_CHILDREN`) — пункт «Далі для Python» у 4.4
- [x] Таймери POSIX ([опис](userland/HXLIBC.md#таймери-posix)): `timer_create`/`timer_settime`/`timer_gettime`/`timer_getoverrun`/`timer_delete` на об'єктах `Timer` ядра, `SIGEV_SIGNAL` (бейдж на кожен таймер у повідомленні потоку сигналів, `SI_TIMER` і `si_value`, пропущені спрацювання з лічильника ядра), `SIGEV_THREAD` (потік на таймер), `SIGEV_NONE`, `TIMER_ABSTIME` для `CLOCK_REALTIME`/`CLOCK_MONOTONIC`, до 32 таймерів на процес; тести в `hxlibc-test`
- [x] Таймери POSIX, виправлення: `TimerRead` обнуляє лічильник `expirations`, тож `hxlibc` накопичує його в записі таймера (`timer_gettime` більше не «з'їдає» спрацювання до потоку сигналів), а запізніле повідомлення без нових спрацювань сигналу не дає (раніше після вимкнення приходив зайвий сигнал і обнуляв `timer_getoverrun`; стрес-прогін 20×/40× на x86 KVM і riscv64). Ядро в `expire` тепер збільшує лічильник до сигналу повідомлення
- [ ] Таймери POSIX далі: `timer_getoverrun` для `SIGEV_THREAD`, таймери на годинниках часу процесора, абсолютний `CLOCK_REALTIME`, що стежить за зміною часу (`clock_settime`)
- [x] Часові пояси ([опис](userland/HXLIBC.md#прогалини-закриті-для-портування)): рядки POSIX `TZ`, файли TZif v1–v4, `/etc/localtime`, `mktime` з `tm_isdst`; тест `time_zones` у `hxlibc-test` (зроблено кроком 5 `hxlibc`). Сама база tz в образі — пункт «Далі для Python» у 4.4
- [x] NTP-клієнт: утиліта `sntp` (RFC 4330: перевірка джерела, режиму, stratum і власної позначки часу; `-s` ставить годинник, `-i` — періодично); `cargo xtask system` питає сервер на боці хоста
- [ ] Автоматичний час: служба `clock` (`sntp -s -i`), вибір поясу в «Налаштуваннях», спільний крейт `hxzone` ([опис](userland/HXTIME.md#часовий-пояс)) — написано; лишилося перевірити на платі, пояс для консолі, збереження часу між запусками, NTS, запуск `sntp` без root

---

## 3. Користувачі, права і безпека

Модель — гібрид. Назовні це повна POSIX-семантика (UID/GID, права `rwx`, setuid), щоб працював
звичайний софт. Усередині кожен доступ — capability, тож навіть UID 0 не має прямого доступу до
пам'яті драйверів, ядра чи чужих процесів, якщо йому не видали відповідну capability. Механізми
обмеження взято з BSD: Capsicum (FreeBSD), `pledge`/`unveil` (OpenBSD), `doas`, `securelevel`.

### 3.1 Облікові дані і права
- [x] Облікові дані процесу в `hxproc` ([опис](userland/HXPROC.md#облікові-дані)): real/effective/saved UID і GID, до 16 додаткових груп, успадкування дитиною, правила `setresuid`, право сигналити за UID (`hxproc` 1.5); у `hxlibc` — `getuid`…`setresgid`, `getgroups`/`setgroups`/`initgroups`; тест `hxlibc-test` (дитина скидає root і перевіряє відмови)
- [x] Облікові дані в `hxvfs` ([опис](userland/HXVFS.md#права-доступу)): облікові дані належать сеансу (як `f_cred` у FreeBSD); сеанс з чужими обліковими даними відкриває і змінює лише власник самого endpoint `/svc/vfs` (`attach_as`, `set_credentials`, `hxvfs` 1.5); `hxproc` більше не дає дітям `/svc/vfs`, а відкриває кожній сеанс з її обліковими даними (`/vfs/root`) і оновлює його до зміни UID
- [x] Права файлів `rwx` для user/group/other, `x` на кожному каталозі шляху, sticky bit, власник нового вузла (UID творця, група каталогу, як у BSD), `chmod`/`chown`/`access`, `O_SEARCH`-відкриття каталогу, `umask` у `hxlibc`; тести в `hxvfs-test` і `hxlibc-test` (дитина з UID 1000)
- [x] setuid/setgid при запуску програми (видає `hxproc`, не ядро): `hxproc` читає програми через `hxvfs` від імені того, хто запускає (`EXECUTE` як `O_EXEC`, право `x`; `open_image` для читання того самого вузла без гонки), effective і saved ID з власника файла, `issetugid`; тест — копія `hxlibc-test` у `/tmp` з `04711`, яку запускає користувач 1000
- [x] Власники з cpio в initfs (`hxinitrd` 3.0 віддає `uid`/`gid` запису; `xtask` кладе `/home/user` з власником 1000:1000, `/root` і `/etc/master.passwd` з режимами 0700/0600)
- [x] Записуваний корінь ([опис](userland/HXVFS.md#union-корінь)): `hxvfs overlay=МіБ` — union поверх initfs з верхнім шаром tmpfs (копіювання вгору, whiteout, злиття каталогів). Замінив `copy=/шлях`. Зміни живуть до перезавантаження, до `hxfs`; перейменування каталогу з нижньою частиною — EXDEV
- [x] Псевдотермінали як у BSD ([опис](userland/HXVFS.md#псевдотермінали)): `/dev/ptmx`, `/dev/pts/N`, спільна з `hxcon` дисципліна `hxtty`, `SIGWINCH`, `SIGHUP` при закритті головного кінця; `posix_openpt`, `ptsname`, `openpty`, `login_tty` у `hxlibc` (`forkpty` — після `fork`)
- [x] Ріст пам'яті процесу ([опис](userland/HXPROC.md#устрій)): `hxproc` 2.1 `memory(size_bits)` у межах квоти, `hxrt` просить блоки по 4 МіБ, коли Untyped закінчились; вмикають `hxlibc` і Nook. Тест у наборі `hxproc`
- [ ] Ріст пам'яті для всіх програм на `hxrt` (зараз вмикається явно), повернення звільненої пам'яті в пул до завершення процесу, окремі квоти для програм
- [x] `umask`, ігноровані сигнали й маска сигналів переживають `posix_spawn` і `exec*` ([опис](userland/HXPROC.md#протокол-hxproc-22)): `hxproc` 2.2 `stage_inheritance`, запис успадкування в блоці старту 2.2 (після оточення, без зміни розкладки), `POSIX_SPAWN_SETSIGMASK` з непорожньою маскою; тест `inheritance` у `hxlibc-test`
- [x] `nosuid` і `noexec` для монтувань ([опис](userland/HXVFS.md#запуск)): `MountOptions` у `hxvfs`, `hxvfs` 2.6 `image_status` (статус програми без бітів set-ID на `nosuid`), `noexec` відмовляє `EXECUTE` і `open_image`; `/tmp` — `nosuid`, `/dev`, `/dev/pts`, `/dev/shm` — `nosuid,noexec`; тести в `hxvfs-test`, `hxlibc-test` і `cargo xtask system`
- [x] `noexec` для `mmap(PROT_EXEC)`, `mprotect` і `dlopen` ([опис](userland/HXVFS.md#захищені-посилання-і-noexec-для-mmap-29)): `hxvfs` 2.9 `mount_options`, перевіряє `hxlibc`; тести в `hxlibc-test`
- [x] Час змін у `hxvfs` (`st_mtime`/`st_atime`/`st_ctime`, `set_times`/`set_times_at`, `futimens`/`utimensat` у `hxlibc`); `touch -t` і `ls -l` у `cargo xtask system`
- [x] Жорсткі посилання в `hxvfs` (`link` у tmpfs, `nlink`), `ln` у `hxutils`; перевірка в `cargo xtask system`
- [x] Символьні посилання ([опис](userland/HXVFS.md#символьні-посилання)): `hxvfs` 2.5 — вузол `KIND_SYMLINK` у tmpfs, initfs (cpio `0120000`) і union-корені, розкриття в обході шляху з межею 32 (`Loop`/ELOOP), `NOFOLLOW`, створення через висяче посилання, `symlink`/`read_link`/`status_link`/`change_owner_link`/`set_times_link`/`link_resolved`; у `hxlibc` — `symlink(at)`, `readlink(at)`, `lstat`, `fstatat`/`fchownat`/`utimensat`/`linkat` з прапорцями, `lchown`, `O_NOFOLLOW`, `DT_LNK`, `S_ISLNK`, фізичні `realpath` і `getcwd` після `chdir` через посилання; `ln -s`, `readlink`, `ls -l` з `->` у `hxutils`. Тести: `symlinks` у `hxvfs-test`, `symbolic_links` у `hxlibc-test`, `ln -s` у `cargo xtask system`
- [x] Захищені посилання і файли в sticky-каталогах, межі жорстких посилань ([опис](userland/HXVFS.md#захищені-посилання-і-noexec-для-mmap-29)); `faccessat(AT_SYMLINK_NOFOLLOW)` через `hxvfs` 2.11 `access_link`; тести в `hxvfs-test` і `hxlibc-test`
- [ ] `nlink` для жорстких посилань cpio в `initfs` (зараз кожна назва — окремий вузол)
- [ ] ACL у стилі NFSv4 (як у FreeBSD) — пізніше
- [x] Читання `/etc/passwd` і `/etc/group` у `hxlibc` ([опис](userland/HXLIBC.md#користувачі)): `getpwnam`/`getpwuid`/`getpwent`, `getgrnam`/`getgrgid`/`getgrent`, варіанти `_r`, `getgrouplist`; файли з `userland/etc` в образі
- [x] `/etc/master.passwd` (формат FreeBSD, 10 полів, `0600`) з хешами bcrypt `$2b$` (власний крейт `hxcrypt`, алгоритм OpenBSD, перевірка на тестових векторах на хості); `getpw*` читає його, коли може (root), інакше `/etc/passwd` з паролем `*`; `crypt`, `crypt_checkpass`, `crypt_newhash` у `hxlibc` ([опис](userland/HXLIBC.md#користувачі))
- [x] Блокування `master.passwd` при одночасних змінах (`flock`, [опис](userland/HXAUTH.md#passwd)); одночасні зміни окремим тестом не перевірено
- [ ] `pwd_mkdb` і бази `.db` для швидкого пошуку

### 3.2 Вхід і підвищення прав
- [x] `login`, `getty`, `passwd`, `su` ([опис](userland/HXAUTH.md)): `hxinit` тримає `getty` на консолі (`respawn`), `login` питає пароль навіть для неіснуючого імені, пауза 1 с після невдачі; `su` (лише група `wheel`) і `passwd` — setuid-програма `hxauth` (`04755`); атомарна заміна файлів паролів через `fsync` + `rename`; сценарій у `cargo xtask system` (зміна паролів, невдалий вхід, вхід користувачем, відмова читати `master.passwd`, `su` з хибним і правильним паролем)
- [x] Причина смерті процесу не затирається (знайдено і виправлено 2026-12-24): потік, що дав збій під час знищення процесу, підміняв `SIGTERM`/`SIGKILL` у `waitpid` на `SIGSEGV`; тест `ends_while_busy`
- [x] `fesetenv(FE_DFL_ENV)` під QEMU TCG (виправлено 2026-12-24): TCG перевіряє `fldenv` як запис і падає на незмінній пам'яті, тож стан вантажиться з копії на стеку
- [ ] Автоповтор клавіші: 2026-12-24 `held_backspace` у `cargo xtask system` (x86_64, KVM) один раз дав 2 стирання замість ~45; 190 повторів збою не відтворили, причина невідома
- [x] Терміни дії пароля й облікового запису (`pw_change`, `pw_expire`) у `login`, `su`, `doas` ([опис](userland/HXAUTH.md#терміни-дії)); перевірка в `cargo xtask system`
- [ ] Порожні паролі `root` і `user` у живому образі: перший вхід без пароля; інсталятор має вимагати пароль. `login.conf` (класи)
- [x] `nook-dm` — графічний вхід ([опис](userland/HXAUTH.md#вхід)): тема, акцент і шпалери Nook, вибір користувача,
  кнопки вимкнення й перезавантаження; вікно без привілеїв (`_dm`), пароль перевіряє `hxdm`. Три режими
  (`loginmode`, сторінка Login у «Налаштуваннях»): `nook-dm`, консоль із переходом у Nook, лише консоль. Перевірка —
  `cargo xtask installed --arch x86_64 --kvm --first-start`
- [ ] `nook-dm`: перевірити в QEMU натискання кнопок живлення і сторінку Login у «Налаштуваннях»; блокування екрана; зміна
  простроченого пароля у вікні; кілька сеансів
- [x] Перший запуск встановленої системи без облікового запису: ім'я комп'ютера, користувач, пароль (`getty -s`)
- [x] Перший запуск: розділ підкачки обраного розміру
- [ ] Перший запуск: розтягування тому на всю картку
- [x] Керування користувачами `pw` і журнал входів `who`, `last`, `lastlogin` ([опис](userland/HXAUTH.md#pw)); перевірка в `cargo xtask system`
- [x] `doas` замість `sudo` ([опис](userland/HXAUTH.md#doas)): формат `doas.conf` OpenBSD (`permit`/`deny`, `nopass`, `keepenv`, `setenv`, `:група`, `as`, `cmd`/`args`, останнє правило виграє), перевірка власника й прав конфігу, `-n`, `-s`, `-u`, `-C` без привілеїв; `/etc/doas.conf` — `permit :wheel`; перевірка в `cargo xtask system`
- [x] `doas persist`, `-L`, `nolog` і журнал автентифікації `doas`, `su`, `login` у `syslog` ([опис](userland/HXAUTH.md#doas)); перевірка в `cargo xtask system`
- [ ] `securelevel`: після старту навіть root не може змінювати незмінні файли, вантажити драйвери чи писати в сирі диски

### 3.3 Пісочниці
- [ ] Capsicum: `cap_enter` (процес втрачає доступ до глобальних просторів імен), `cap_rights_limit` на дескриптор — прямо через звуження capability
- [ ] `pledge` і `unveil` у базі: зроблено для утиліт `hxutils`, що читають, друкують чи змінюють файли; лишились решта утиліт,
  оболонка й демони
- [x] `pledge` і `unveil` ([опис](userland/HXVFS.md#корінь-і-видимість-chroot-unveil-pledge)): обіцянки перевіряє кожен сервер до обробника, видимість шляхів — `hxvfs`; `hxlibc-test unveil`
- [ ] Кожен сервіс з `hxinit` отримує лише задекларовані capability (принцип найменших привілеїв за замовчуванням)

### 3.4 Криптографія і випадковість
- [x] Випадковість: ядро збирає ентропію на старті (`RDRAND`/`RNDR`/`Zkr`, seed прошивки й device tree, лічильник), кожен процес отримує 32 байти `seed` у блоці старту від CSPRNG батька, `hxrt::random` — ChaCha20 зі стиранням ключа (запасний варіант — джиттер таймера); `getentropy`, `arc4random*` у `hxlibc`; `/dev/random` і `/dev/urandom` у devfs (запис домішує дані в генератор `hxvfs`), тест у `hxvfs-test`
- [x] Перезасівання `hxrt::random` під час роботи ([опис](userland/HXRT.md#випадковість)): `RDRAND` і `RNDR` кожні 128 КіБ або 60 с; тест у `hxrt-test`
- [ ] Ентропія на riscv64 після старту: `Zkr` з user space недоступний, потрібен virtio-rng або виклик ядра (зараз домішується лише лічильник)
- [x] `hxsign`: SHA-256, SHA-512 і Ed25519 (RFC 8032, перевірка відкидає `s ≥ L`) без сторонніх бібліотек,
  тести на векторах RFC і хибних підписах у `cargo xtask check`
- [ ] Решта базової криптографії: ChaCha20-Poly1305, Ed25519 зі сталим часом підпису (зараз підпис — лише в
  xtask на хості, в системі тільки перевірка); bcrypt уже є в `hxcrypt`

### 3.5 Довірене завантаження
- [x] Підписи пакетів `pantry` (Ed25519, ключ `main.pub` в образі)
- [ ] Підписи образів системи (Ed25519), перевірка в hxboot і при оновленні
- [ ] UEFI Secure Boot для hxboot (власні ключі в прошивці), measured boot у TPM — пізніше

---

## 4. hxlibc

Власна C-бібліотека, написана на Rust з C ABI. Повна сумісність з POSIX.1-2024 і ISO C17. API ближче
до BSD (`strlcpy`, `reallocarray`, `arc4random`, `err.h`, `kqueue`), жодного GNU-коду і GNU-розширень
за замовчуванням. Пріоритети: швидкість, безпека, чиста структура.

### 4.1 Структура
- [x] Перший крок `hxlibc` ([опис](userland/HXLIBC.md)): крейти `hxlibc` (rlib) і `hxcrt` (`libc.a` з точкою входу для `main`), чисті заголовки `errno.h`, `fcntl.h`, `unistd.h`, `spawn.h`, `sys/wait.h`, `sys/stat.h`, `sys/types.h`, `stdlib.h`, `string.h`, `stdio.h` (лише `rename`); `errno` у TLS; таблиця дескрипторів поверх `hxvfs` (`open`/`openat`/`creat`, `read`, `write`, `lseek`, `close`, `dup*`, `fcntl`, `pipe`/`pipe2`, `chdir`, `getcwd`, `mkdir`, `unlink`, `rmdir`, `rename`); `posix_spawn`/`posix_spawnp` з діями над файлами, `waitpid`/`wait`, `getpid`/`getppid`, `exit`/`atexit`/`_exit`; `xtask` збирає програми на C через clang і ld.lld; `hxlibc-test` на C у `cargo xtask system` на всіх трьох архітектурах
- [x] `hxlibc` крок 2 ([опис](userland/HXLIBC.md#stdio)): `malloc`-сімейство поверх купи `hxrt`, `stdio` (`FILE` з буфером і локом, `fopen`…`getline`, `printf`-сімейство з `%f`/`%e`/`%g`, `%n` завершує процес), `stat`/`fstat`/`fstatat` і `struct stat` як у FreeBSD, `opendir`/`readdir`, `strto*`, `strerror`, рядкові функції; `hxlibc-test` на всіх трьох архітектурах
- [x] Крейт `userland/libc`: модулі за заголовками POSIX (`string`, `stdio/`, `stdlib`, `unistd`, `pthread/`, `signal/`, `time`, `locale`, `math`, `net/`, `fenv`, `iconv`, …). Відхилення від плану: замість окремого `arch/{x86_64,aarch64,riscv64}` архітектурний код живе в модулі своєї функції під `cfg(target_arch)` (`jump.rs` — `setjmp`, `fenv.rs`, трампліни сигналів у `signal/`), а `crt0` і самопереміщення — у `hxrt`: так переносна логіка і три її реалізації лежать поруч і не розходяться
- [ ] Рукописні чисті заголовки `include/` (лише POSIX + BSD-розширення під макросами видимості), перевірка сигнатур заголовків проти Rust у `xtask check` (імена вже звіряються: функція з заголовка, якої немає в `libc.a`, зупиняє збірку)
- [x] Статична збірка `libc.a` (лише C-символи `hxlibc`, злиті в один об'єкт, з видимістю `default`, щоб модулі `dlopen` бачили libc програми). Динамічна `libc.so` з `PT_INTERP` — пункт «Динамічне завантаження далі» в розділі 2.2: завантажувач живе в самій `hxlibc`, окремий `hxld.so` не потрібен
- [x] Зліпок функцій `hxlibc` ([опис](userland/HXLIBC.md#зліпок-функцій)): `cargo xtask symbols`, частина `check`

### 4.2 Безпека
- [x] Власний захищений `malloc` — `hxheap` ([опис](userland/HXRT.md#аллокатор)): класи розмірів, метадані окремо від даних, рандомізація, перевірка подвійного й чужого `free`; host-тести і `hxlibc-test`
- [ ] `hxheap` далі: guard-сторінки навколо великих блоків, затирання при звільненні (опція)
- [x] Перевірки меж у стилі `_FORTIFY_SOURCE` ([опис](userland/HXLIBC.md#перевірка-меж-буферів)), увімкнені за замовчуванням для C з оптимізацією; тести в `hxlibc-test`
- [ ] `_FORTIFY_SOURCE` для C++ і перезбирання з ним уже зібраних портів (Mesa, LLVM, SDL2)
- [x] Stack protector: `__stack_chk_guard` заповнює `hxrt::random` до `main` (молодший байт нульовий, щоб рядкові функції не прочитали canary), C-програми й порти збираються з `-fstack-protector-strong` (на x86_64 — `-mstack-protector-guard=global`, бо TLS-варіант Linux тут не діє), `__stack_chk_fail` завершує процес через `SIGABRT`; тест `stack_protection` у `hxlibc-test` (переповнення буфера на стеку дитини дає `SIGABRT`, коректний запис — ні)
- [ ] Shadow call stack на aarch64/riscv64, CET (IBT/SHSTK) на x86_64, де доступно
- [x] Небезпечні інтерфейси прибрано або вони завершують процес: `gets` немає ні в `stdio.h`, ні в бібліотеці, `%n` у `printf`-сімействі викликає `abort` (у `scanf` `%n` лишається — він безпечний); тест «printf with %n ends the process» у `hxlibc-test`
- [x] PIE, RELRO і BIND_NOW за замовчуванням для всіх програм: таргети Rust — static PIE з повним RELRO (2.1), C-програми й порти — `-static -pie -z relro -z now -z text` (`LINK_FLAGS` у xtask), спільні об'єкти для `dlopen` — `-z now` і RELRO лише для читання після релокацій (2.2); перевірено запуском усіх програм у `cargo xtask system` на трьох архітектурах

### 4.3 Швидкість
- [x] `memcpy`/`memset`/`memcmp`/`strlen`/`strchr` на SIMD — `hxmem` ([опис](userland/HXLIBC.md#рядки-й-числа)): SSE2 і `rep movsb` (ERMS вибирається при старті), NEON, слово на riscv64; host-тести
- [ ] `hxmem` далі: AVX2, RVV, власні `memcpy`/`memset`/`memcmp` на riscv64 (зараз `compiler_builtins`); порівняльний бенчмарк
- [x] `malloc` з кешами на потік ([опис](userland/HXRT.md#аллокатор)): 4 потоки в `hxrt-test` (налагоджувальна збірка, KVM) — 14 598 нс на раунд до, 343 нс після
- [x] Futex у user space ([опис](userland/HXLIBC.md#потоки-і-futex)): `hx_futex_wait`/`hx_futex_wake` — черга очікування в `hxlibc` (parking lot), власна notification і таймер ядра на кожен потік, таймаути, `EAGAIN`/`ETIMEDOUT`/`EINTR`; на ньому `Mutex`/`Condvar`/`RwLock`/`Once` і паркування потоків у Rust `std`; тести в `hxlibc-test` і `hxstd-test`
- [x] `pthread_mutex` (з перевіркою помилок за замовчуванням, як у FreeBSD; рекурсивні, `timedlock`), `cond` (з `CLOCK_MONOTONIC`), `rwlock`, `once`, `barrier`, `spin`, семафори — поверх futex з атомарним швидким шляхом ([опис](userland/HXLIBC.md#потоки-і-futex)); тести в `hxlibc-test` на всіх трьох архітектурах
- [x] Черги очікувачів futex з хешем за адресою (64 кошики, FIFO)
- [x] Спільні між процесами м'ютекси й семафори (`PTHREAD_PROCESS_SHARED`, `sem_open`)
- [x] `clock_gettime` без syscall (розділ 1.13): монотонний час — лічильник процесора через `hxrt::time`, реальний — той самий лічильник плюс зсув, який процес один раз бере в `hxtime` ([опис](userland/HXLIBC.md#час))
- [ ] Буферизований `stdio` з пакетною передачею через кільця `hxproto`

### 4.4 Повнота
- [x] Потоки POSIX, перший крок ([опис](userland/HXLIBC.md#потоки-і-futex)): `pthread_create`/`join`/`detach`/`self`/`equal`, атрибути (стек, від'єднання), ключі TLS з поколіннями і деструкторами при виході потоку, `sched_yield`; `__thread` уже працює (TLS з `PT_TLS` у `hxrt`)
- [x] Потоки POSIX, крок 2 ([опис](userland/HXLIBC.md#завершення-і-скасування-потоків)): `pthread_exit` з будь-якої глибини (асемблерна точка виходу для трьох архітектур) і в головному потоці (процес живе, доки є потоки), `pthread_cleanup_push`/`pop` з ABI FreeBSD, відкладене скасування (`pthread_cancel`, `pthread_testcancel`, `pthread_setcancelstate`) з точками скасування в очікуваннях `futex`, умовних змінних, семафорах, `join`, снах і на вході блокуючих викликів вводу-виводу, `pthread_attr_setstack` (стек користувача в `hxrt::thread::Builder::given_stack`), `pthread_getattr_np`; тести в `hxlibc-test`
- [x] Скасування перериває запит до сервера, що блокує; `pthread_kill` іншому потоку; прив'язка до CPU (`cpuset_setaffinity`, `sched_setaffinity`); `<threads.h>`; межа стеку `pthread_attr_setguardsize`
- [ ] Потоки POSIX далі: асинхронне скасування (`PTHREAD_CANCEL_ASYNCHRONOUS` — зараз `ENOTSUP`; потрібне перенаправлення потоку, як для сигналів)
- [x] Сокети `AF_UNIX`, `SOCK_STREAM` ([опис](userland/HXVFS.md#сокети-af_unix-24)): `hxvfs` 2.4 (пара, `bind` у
  tmpfs, `listen`/`accept`/`connect`, `shutdown`, передача дескрипторів), увесь BSD API у `hxlibc` з
  `SCM_RIGHTS`; тести в наборі `hxvfs` і `hxlibc-test` на трьох архітектурах
- [ ] Сокети далі: `SOCK_DGRAM`/`SOCK_SEQPACKET`, `SO_PEERCRED`, права, прив'язані до байтів повідомлення (зараз
  можуть прийти раніше за дані), справжні `SO_RCVBUF`/`SO_SNDBUF`; `AF_INET`/`AF_INET6` — разом з мережевим стеком
- [x] Локалі: лише `C`, `POSIX` і `C.UTF-8` (як в OpenBSD і musl), `wchar.h`/`wctype.h` (крок 4), `iconv` ([опис](userland/HXLIBC.md#iconv)) для UTF-8, UTF-16 і UTF-32 (BE, LE і з BOM), Latin-1, ASCII і `WCHAR_T` з помилками `EILSEQ`/`EINVAL`/`E2BIG` за POSIX, символ, якого немає в цільовому наборі, стає `?` і рахується в результаті; тест `conversions` у `hxlibc-test`
- [x] `libm`: власний крейт `hxmath` за алгоритмами FreeBSD msun / musl ([опис](userland/HXLIBC.md#математика)), точність до 1 ULP (кілька функцій — до 2), Пейн–Генек для тригонометрії, `float`-версії, `math.h`; перевірка на host проти бібліотеки host і в `hxlibc-test`/`hxstd-test` на трьох архітектурах
- [x] `strtod`/`strtof`/`atof` з правильним округленням (десятковий і шістнадцятковий запис, `inf`/`nan`, `ERANGE`) і `setjmp`/`longjmp`/`sigsetjmp`/`siglongjmp`/`_setjmp` для трьох архітектур ([опис](userland/HXLIBC.md#переходи-setjmp-і-longjmp))
- [x] `libm`: `erf`/`erfc` (ряд і ланцюговий дріб Лентца з точним `exp(-x²)`), `tgamma`/`lgamma`/`lgamma_r`/`signgam` (Ланцош g=7, відбиття, точні факторіали, без переповнення на проміжних кроках), `fma`/`fmaf` з одним округленням (добуток у `u128`, субнормальні числа); перевірка на host проти бібліотеки host (`fma` — побітово) і в `hxlibc-test` на трьох архітектурах
- [x] `fenv.h` ([опис](userland/HXLIBC.md#математика)): прапорці винятків, режими округлення й середовище для x87+SSE (x86_64), FPCR/FPSR (aarch64) і `fcsr` (riscv64), `FE_DFL_ENV`, `feholdexcept`/`feupdateenv`; тест `floating_environment` у `hxlibc-test` (ділення на нуль, неточність, округлення вгору й униз)
- [ ] `libm` далі: власні `float`-ядра (швидші за обчислення в `double`)
- [x] Бібліотека C, крок 3: `qsort`/`qsort_r`/`bsearch`, `abs`/`div`, `rand`/`rand_r`, `atoll`, `getopt` з `optreset`, `strtok`/`strtok_r`/`strsep`, `strncpy`/`strncat`/`stpcpy`/`stpncpy`, `strpbrk`, `strcasecmp`, `memmem`/`memrchr` — тести в `hxlibc-test`
- [x] Бібліотека C, крок 4 — те, що потрібно Python 3 і fastfetch ([опис](userland/HXLIBC.md#для-python-і-fastfetch)): `scanf`-сімейство; локалі `C`/`POSIX`/`C.UTF-8` (`setlocale`, `newlocale`/`uselocale`, `localeconv`, `nl_langinfo`, `MB_CUR_MAX`); `wchar.h`/`wctype.h` (UTF-8 без overlong і сурогатів, `wcwidth`, широкий `stdio`); `mkstemp`/`mkdtemp`/`tmpfile`, `popen`/`pclose`/`system`, `freopen`, `flockfile`; `statvfs`, `pathconf`, `fchdir`, `closefrom`, `scandir`, `fnmatch`, `basename`/`dirname`; `getrlimit`/`setrlimit` (`NOFILE` справді обмежує), `getrusage`, `clock`, `times`, годинники часу процесора (облік `SchedContextConsumed` у `hxrt`); `setitimer`/`getitimer` (`ITIMER_REAL`), `sigaltstack` і `SA_ONSTACK`; `random`/`initstate`, `drand48`-сімейство, `strptime`, `err`/`warn`, `getprogname`, `__stack_chk_fail`, `__cxa_atexit`/`quick_exit`, `dlfcn.h` для статичної збірки, атрибути й імена потоків, `pthread_kill`, `utime`; повний набір `errno` FreeBSD; тести в `hxlibc-test` на трьох архітектурах. Самі Python і fastfetch ще не збиралися
- [x] Бібліотека C, крок 5 — прогалини для портування ([опис](userland/HXLIBC.md#прогалини-закриті-для-портування)): `regex.h` на новому крейті `hxregex` (POSIX BRE/ERE, лінійна машина Пайка, перебір лише для зворотних посилань з лімітом кроків; на ньому ж `grep` з `hxutils`); `getopt_long`/`getopt_long_only`; `glob` з прапорцями FreeBSD; `%a`/`%A`; `sigwait`/`sigwaitinfo`/`sigtimedwait`; часові пояси (рядки POSIX `TZ`, файли TZif v1–v4, `/etc/localtime`, `mktime` з `tm_isdst`); мережеві імена (`inet_pton`/`ntop`, `getaddrinfo`/`getnameinfo` для числових адрес, `localhost`, `/etc/hosts` і `/etc/services`, `getservby*`, `getprotoby*`, `gethostby*`, заголовки сокетів; `socket` чесно повертає `EAFNOSUPPORT`, `getifaddrs` — порожній список); `sysctl`/`sysctlbyname` лише для читання (`kern.*`, `hw.*`); тести в `hxlibc-test` на трьох архітектурах
- [ ] Далі для Python: база часових поясів TZif в образі (`/usr/share/zoneinfo`) і `/etc/localtime` від встановлювача; час процесора дітей у `getrusage(RUSAGE_CHILDREN)` і `times` (зараз 0 — потрібне збирання в `hxproc`); `ITIMER_VIRTUAL`/`ITIMER_PROF`; решта `RLIMIT_*` (зараз приймається лише `RLIM_INFINITY`, справжня межа — тільки `RLIMIT_NOFILE`); `long double` у `printf`. Уже є: `AF_INET`/`AF_INET6` і DNS через `hxnet` (розділ 7), відомості для fastfetch через `sysctl`, символьні посилання й `ttyname`
- [ ] Рідкісне зависання `hxrt-test` на кроці «mutex» (riscv64, TCG, smp 4: 1 з 4 запусків 2026-12-10, три повтори пройшли); знайти втрачене пробудження в `hxrt` м'ютексі чи futex на riscv64
- [x] Зависання зупиненого процесу (знайдено і виправлено 2026-12-24): потік сигналів звільняв пам'ять і брав замки таймерів та `sigwait`, коли інші потоки вже утримано, і чекав на замок купи вічно. Ймовірно, це й було рідкісне зависання на «job control» (2 з 7 запусків 2026-12-09). Стрес-тест: 60 зупинок процесу з таймером 1 мс і двома потоками, що виділяють пам'ять (`hxlibc-test`); без виправлення зависав
- [ ] Тести відповідності POSIX у `cargo xtask test` (власні + libc-test під MIT як зовнішній інструмент перевірки)

### 4.5 Інструменти
- [x] Ціль Rust `{arch}-unknown-hamixos` з `std` поверх hxlibc ([опис](userland/STD.md)): `target_os = "hamixos"` у `std` і `libc` патчем `userland/std/hamixos.patch` до `rust-src` поточного тулчейна (без власної гілки компілятора), `xtask` накладає його в `target/std-src` і збирає `std` через `-Zbuild-std` офлайн з vendored-залежностей `rust-src`; `libc.a` лише з C-символами (злиття в один об'єкт і `--keep-global-symbols`, як relibc), крейт `hxlibc-link` підключає його й стежить за змінами; у `hxlibc` для цього — futex, потоки й ключі, `readv`/`writev`, `unlinkat`, `O_NOFOLLOW`, `realpath`, `strerror_r`, `sysconf`, `arc4random_buf`/`getentropy`; `hxstd-test` (`fs`, потоки, `mpsc`, `Condvar`, `thread_local!`, час, оточення) у `cargo xtask system` на всіх трьох архітектурах
- [x] `std::process::Command` ([опис](userland/STD.md)) через гілку `posix_spawn` без `fork`: `status`, `output` (два канали через `poll` і `O_NONBLOCK`), `spawn` з каналами, `Stdio::null`, оточення дитини, `NotFound`; у `hxlibc` — `posix_spawnattr_{get,set}sig{default,mask}` (непорожня маска дитини — `ENOTSUP`), `FIOCLEX`/`FIONCLEX`/`FIONBIO`; тест `processes` у `hxstd-test` на всіх трьох архітектурах
- [x] Поточний каталог дитини ([опис](userland/HXLIBC.md#процеси)): `hxproc` 1.6 `stage_directory` дає дитині дескриптор каталогу як `/vfs/cwd` (capability, а не шлях); `hxlibc` обчислює шлях для `getcwd` ліниво підйомом через `..` з пошуком за пристроєм і inode; `posix_spawn_file_actions_addchdir`/`addfchdir` (і `_np`), відносний шлях програми від каталогу дитини; `Command::current_dir` у `std`; тести в `hxlibc-test` і `hxstd-test` на всіх трьох архітектурах
- [ ] `std` далі: `uid`/`gid`/`pre_exec`, `POSIX_SPAWN_SETSID`, успадкування маски сигналів дитиною, `std::net` після сокетів, `current_exe`, розмотування й `backtrace`, `cargo test` для цілі hamixos
- [x] `hxtop` — монітор системи з власним виглядом HamixOS ([опис](userland/HXTOP.md)): процесор (графік, ядра, назва), сервери системи поряд із процесами, пам'ять, мережа, процеси з сортуванням, фільтром і сигналами, миша xterm, розмір з `TIOCGWINSZ`/`SIGWINCH`, лише змінені клітинки truecolor і кадр лише після виміру чи вводу; `hxtop -b` для скриптів; перевірка в `cargo xtask system`
- [x] Перенесення `hxsh` на `std`, потім `hxutils` (6.1): обидва — програми на `std` у робочому просторі `userland/std`, спільні обгортки POSIX у крейті `hxposix`
- [ ] Системний компілятор — clang/lld (як у FreeBSD), без GCC і binutils; кроскомпіляція з хоста через `cargo xtask sysroot`
- [x] Основа для C++ і Mesa в `hxlibc`: `__cxa_atexit`/`__cxa_finalize`, `__cxa_thread_atexit_impl` (деструктори `thread_local` у зворотному порядку при виході потоку і в `exit`), `dl_iterate_phdr` (`<link.h>`, `<elf.h>`; заголовки програми з `__ehdr_start`, зсув PIE з `PT_PHDR`), `getauxval` (`<sys/auxv.h>`: `AT_PHDR`, `AT_PHENT`, `AT_PHNUM`, `AT_PAGESZ`, `AT_BASE`, `AT_ENTRY`; решта — `ENOENT`), `sched_getaffinity` з `cpu_set_t` і `CPU_*`, `get_nprocs` (`<sys/sysinfo.h>`); тест `graphics_support` у `hxlibc-test`. `dlpi_tls_data` поки `NULL`, `AT_HWCAP` ще не заповнюється (програми мають самі перевіряти CPU через `cpuid`)
- [x] C++ на HamixOS (x86_64; [опис](userland/PORTS.md#c-llvm-і-mesa)): порт `llvm-runtimes` — статичні libc++, libc++abi, libunwind 23.1.7 (Apache 2.0 WITH LLVM-exception) з латкою платформи `__hamixos__`; заголовки `hxlibc` придатні для C++ (`<sys/cdefs.h>`, `__restrict`), `crt` запускає `__init_array`/`__fini_array`, POSIX `*_l`, `strtold`, `swprintf` ([опис](userland/HXLIBC.md)); тест `cxx-test` у `cargo xtask system --ports` (потоки, `map`, винятки, глобальні конструктори, `std::filesystem`). compiler-rt не потрібен: вбудовані функції вже є в `libc.a` з `compiler_builtins`. Сторонні залежності (LLVM, Mesa) — порти поза базою системи, на прохання власника
- [ ] C++ і LLVM на aarch64 і riscv64: рецепти ті самі, але кожна збірка LLVM — ~3 години на цій машині; `long double` там — `f128`
- [x] Mesa `lavapipe` у Nook (x86_64; [опис](userland/PORTS.md#c-llvm-і-mesa)): порти `llvm` (лише бібліотеки, потрібні Mesa, бекенд X86, MCJIT) і `mesa` 26.3.2 (`vulkan-drivers=swrast`, `platforms=wayland`), Wayland WSI з Mesa поверх `hxwayland`; демо `hello-vulkan` з ярликом у меню — вікно xdg-shell, swapchain, трикутник; крок `cargo xtask system --ports`: «drawing with llvmpipe (LLVM 23.1.7, 256 bits), Vulkan 1.4», ~560 кадрів/с під KVM, знімок `hello-vulkan`. Відхилення від плану: (1) без завантажувача Vulkan — `lavapipe` вбудовується статично (`dlopen` без TLS у модулях), точка входу `vk_icdGetInstanceProcAddr`; (2) окрема пам'ять JIT з двома відображеннями не знадобилась — MCJIT пише сторінки, а потім робить їх RX через `mprotect`, тож W^X дотримано послідовно; (3) для `hxlibc` додано `syslog` у системний журнал, `<sys/ioccom.h>`, `%ls`/`%lc`, `flock`, `sync`, `secure_getenv`, `_SC_PHYS_PAGES`; (4) `hxroot` отримав квоту окремої програми (`bin/hxproc%640`), бо спільних 320 МіБ `hxproc` не вистачало на 71-МБ програму поряд із робочим столом
- [ ] Vulkan далі: завантажувач (`libvulkan` + ICD через `dlopen`) після TLS у модулях; `lavapipe` на aarch64/riscv64 (потрібен `AT_HWCAP`, LLVM ~3 години на архітектуру); `VK_KHR_external_memory_fd` (печатки `memfd`)
- [ ] `hxproc`: потокове завантаження ELF (написано 2026-12-24, чекає повного набору тестів): сегменти читаються просто у фрейми образу, образ складається з блоків до 8 МіБ, тож Doom (80 МБ) багаторазово запускається на 1 ГБ, де раніше треба було два суцільні блоки по 128 МіБ
- [ ] Пам'ять у простої (2026-12-24, чекає повного набору тестів): сервери й процеси стартують з 2 МіБ і ростуть на вимогу, `hxroot` не губить пам'ять на вирівнюванні; робочий стіл з терміналом на 1 ГБ — 139 МіБ замість 477
- [x] Блокування файлів: `fcntl` (`F_SETLK`, `F_SETLKW`, `F_GETLK`), `flock`, `lockf` ([опис](userland/HXVFS.md#блокування-файлів-210)), `hxvfs` 2.10, виявлення взаємного блокування; тести в `hxlibc-test`
- [x] Загальносистемний `sync` (`sync_all` у `hxvfs`)
- [x] Пам'ять `hxproc` повертається в `hxroot` (2026-12-19): пул `hxproc` брав блоки через `memory` і ніколи їх не віддавав, тож після `hello-vulkan` (буфер 128 МіБ + образ 64 МіБ) у простої лишалося ~300 МіБ. Тепер `hxroot` 1.3 `lend(size_bits, id)`/`reclaim(id)`: позику відкликає сам `hxroot` (revoke свого оригіналу), тож клієнт може повернути лише своє; `hxproc` віддає вільний верхній блок одразу і лишає собі не більше двох по 8 МіБ. Перевірка в `cargo xtask system --ports`: RSS `hxproc` до і після запуску `hello-vulkan` у консолі (0 КіБ різниці)
- [x] Контур зміни розміру вікна (2026-12-19): `hxwin` 1.7 `outline`, інвертована пунктирна рамка в `hxdisplay`, `nook-ui` показує її, поки тягнуть край; крок `resize_outline` у `cargo xtask system` (пікселі вздовж нового краю змінюються, знімок `resize-outline`)
- [x] SDL2 і Doom HX Edition (2026-12-20, [опис](userland/PORTS.md#sdl2-і-doom-hx-edition)): порт SDL2 2.32 (Wayland через `wl_shm`, звук OSS) і механізм портів на Cargo (`rustport.rs`: вендоринг, залатаний `libc`, латки крейтів). Doom власника працює в обох режимах — SDL2 і `wgpu` на `lavapipe`. Попутно: маска сигналів у `hxlibc` тепер своя в кожного потоку (SDL блокує все у своїх потоках, і `kill` раніше не діяв на процес), `stat("/dev/dsp")`, `SNDCTL_DSP_SETFRAGMENT`, повний `struct timespec` у `<signal.h>`, `uint`/`ushort`; 2 ГБ для `system --ports`. Перевірено лише на x86_64 (порти Mesa/LLVM лише там)
- [ ] Функції для серверів на Rust (`tokio`/`mio`, SQLite, `aws-lc`), 2026-12-24: `EV_CLEAR` як фронт у `kqueue`, `getpeereid` (`hxvfs` 2.12), `getsockopt` для `TCP_NODELAY`/`TCP_KEEPIDLE`/`SO_KEEPALIVE` (`hxnet` 1.3), `getrandom` і `<sys/random.h>`, `KERN_ARND`, `lutimes`, `pipe2(O_NONBLOCK)`, `pthread_*_t` у `<sys/types.h>`, оголошення `kqueue`, `sendmsg`/`recvmsg`, `accept4`, `sysctl`, `setrlimit` у крейті `libc`. Самі сервери під HamixOS не збираються
- [x] `TCP_KEEPIDLE`/`TCP_KEEPINTVL`/`TCP_KEEPCNT`, `SO_ACCEPTCONN`, `TCP_NODELAY`, `SO_LINGER`, строки очікування; порти до 1024 — лише `root`; 32 сокети з 256 лишаються для `root`
- [ ] Doom HX Edition, 2026-12-24: гра з `wgpu` не вміщалася в 96 МіБ на процес — межа тепер частка пам'яті системи (`quota=50%`); музика shareware-епізоду в образі; звук запинався на одному CPU, бо пробуджений потік ставав за всіма, хто рахує, — тепер він допрацьовує свій квант
- [ ] `hxwayland`, 2026-12-24: кадр без проміжних копій для клієнтів з трьома буферами, звірка блоками, `wl_callback` не частіше 60 Гц, `opt-level = 3`; Doom на `wgpu` (2 CPU, KVM) — 26 кадрів/с замість 22, `hxwayland` 5,3 % замість 9,6 %. Чекає повного набору тестів
- [ ] Doom HX Edition: коли вікно нижче за 800 пікселів (екран 1440×900 стискає його до 772), HUD малюється посеред кадру, а внизу лишається чорна смуга; виявлено 2026-12-25 в обох рендерерах, на 1680×1050 усе рівно
- [ ] Nook, 2026-12-24: акцентний колір класичних тем; меню File/Edit/Help за кнопкою «⋮» з підменю при наведенні; у меню підсвічено завжди один рядок — від миші або від клавіш
- [x] Сокети `hxvfs`: `poll` з READ|WRITE реєстрував спостерігача лише на трубі запису, тож нові дані від клієнта не будили `hxwayland`, поки в нього був неповний вихідний буфер — вікно Doom з'являлося й оновлювалося лише тоді, коли інше вікно породжувало події. Тепер спостерігач стоїть на обох трубах (копія notification через `mint`)
- [x] `hxwayland` і зміна розміру: старі кадри, що прийшли до `ack_configure`, підганяли рамку назад під старий розмір, і фокус слав configure з ним же — вікно стрибало між розмірами й мигало. Тепер поки configure не підтверджено, рамка не підганяється, підгонка не виходить за робочу область, а повторний configure шлеться лише з новим розміром; frame-callback тримається, лише коли кадр справді відправлено в `hxdisplay`
- [x] Гонка в `hxposix::sysctl` (2026-12-19): розмір і вміст бралися двома викликами, і новий процес між ними давав `ENOMEM` (`ps` у `hxutils-test` падав зрідка). Тепер буфер із запасом 25 % і повтор на `ENOMEM`, як у FreeBSD `ps`/`top`
- [x] Помилка в `--release` (2026-12-10): вхідна оболонка падала в `$(id -u)` з `/etc/profile` (`hxsh` збій 0x1 за адресою 0x8 у `JoinInner::join`). Причина — у патчі `libc` для `std` `pthread_attr_t` мав 16 байтів, а `hxlibc` пише 24, тож `pthread_attr_init` у `std::thread` затирав сусіднє слово стеку (у debug там був незначущий слот, у release — вказівник на результат потоку). Тепер `[u64; 3]`, а `hxlibc` перевіряє розмір `PthreadAttr` під час збирання; `cargo xtask system --release` знову проходить
- [ ] Розміри й вирівнювання всіх непрозорих типів з патча `libc` (`pthread_*_t`, `sem_t`, `sigset_t`, `stat`…) мають звірятися з `hxlibc` автоматично (тест у `hxstd-test` чи генерація патча з одного опису), щоб така розбіжність не повторилася
- [ ] Ризик: зміни в `std` і `libc` живуть патчем до `rust-src`; при оновленні тулчейна патч може не накластися чи зустріти нову версію `libc` — `xtask` тоді зупиняється з поясненням, а патч треба оновити. Коли ABI `hxlibc` устоїться — внести ціль у upstream Rust і `libc`

---

### 4.6 Ревізія надійності (грудень 2026)

Наскрізний перегляд ядра, серверів і `hxlibc`: спершу — що може зламати, підслухати чи зупинити чужа програма,
далі — швидкість і повнота. Кожен пункт має свій тест у `hxlibc-test`, самотестах серверів чи `cargo xtask system`.

- [x] Безпека capability: відповідь несе capability лише за згоди клієнта; сервер, якому передали endpoint, звіряє його з відомим (`CNodeSameObject`), перш ніж викликати; ніхто, крім власника сервісу, не має endpoint без бейджа; бейджі процесів з епохою, а сервісів — з роллю (`hxproto::role`)
- [x] Закрито шлях до прав `root`: `attach` у `hxvfs` давав сеанс `root` будь-кому, хто мав сам endpoint; запис у програму скидає `S_ISUID`/`S_ISGID`
- [x] Мертві клієнти: `hxproto::holder` звільняє ресурси за відсутністю похідних capability, `hxproto::waiters` не віддає їм даних
- [x] Витоки слотів: сервер, що відмовляв у `notify` (`hxdisplay`, `hxgpu`, `hxinput`), лишав чужу capability в себе, і відмовами можна було вичерпати його CSpace
- [x] Відмови через надлишок: сигнали й notification не блокують `hxproc`, межі на процеси, сокети, дескриптори, блокування й вікна — на користувача
- [x] Ядро: пакетні виклики над слотами, рідша перевірка переривань у довгих операціях, облік часу потоків на інших CPU, межа періоду `SchedControl`; ABI 2.20
- [x] Мережа: `lo0`, збирання IP-фрагментів, строки TCP і закриття напіввідкритих з'єднань, ICMP-сокети, резолвер (`res_query`, кілька серверів, `search`)
- [x] `hxlibc`: `epoll`, `signalfd`, `eventfd`, `timerfd`, SysV IPC, черги POSIX, `fexecve`, `renameat2`, `posix_getdents`, C23 (`stdbit.h`, `stdckdint.h`, нові функції `math.h`), комплексний `long double`, функції Бесселя, UUID, `base64`, `stringlist`, Annex K, `getdate`, `fmtmsg`; `usleep` довший за секунду (раніше `EINVAL`)
- [x] `nice`/`renice` з вагою в планувальнику; командні рядки процесів для `ps`; `env` замінює себе програмою
- [x] `fork` не копіює кадрів, відкладених після `munmap`: після великих відображень дитина була у 3 рази більша й створювалась у 10 разів довше
- [x] `read`/`pread` звичайного файла повертають усе, що просили, а не лише перші 768 байтів чи 64 КіБ; `readv` — так само
- [x] Стежі за мережею й звуком (`hxnet`, `hxaudio`) — спільна черга `hxproto::watchers`: мертві клієнти більше не займають місць назавжди, а дев'ятий, хто чекає на запис у звуковий потік, не засинає без пробудження
- [x] `hxdraw`: порожній перетин прямокутників має нульові обидва боки — `nook-files` падав, коли значок лежав збоку від ділянки перемальовування
- [x] `cargo xtask system --desktop` — лише `pantry` і кроки Nook
- [x] MSI (не лише MSI-X) у `hxdev`; `cargo xtask system --disk`, `--ps2`, `--run` — окремі команди в гості
- [x] Точний `long double` у `printf`/`scanf`/`strtold`/`wcstold`, новий `strfroml` ([опис](userland/HXLIBC.md#числа-long-double-у-тексті)): раніше `%Lf` давав `EINVAL`, а розбір ішов через `double`; `scanf("%f")` більше не округлює двічі; точність понад 65535 цифр не завершує процес
- [x] `O_NONBLOCK`, `O_APPEND` і `SO_RCVTIMEO`/`SO_SNDTIMEO` спільні для копій дескриптора (`dup`) у процесі
- [x] `pthread_getattr_np` головного потоку (раніше `ENOTSUP`); `backtrace` не виходить за межі стека і на riscv64 більше не губить кадрів
- [ ] `SO_REUSEPORT`: `hxnet` не знає користувача сокета, а спільний порт для різних користувачів дозволив би красти чужі з'єднання — спершу потрібен uid у бейджі чи `attach`
- [ ] `fork` на aarch64 під QEMU TCG з `gic-version=2` (GitHub CI) зрідка дає другий процес, що продовжує виконання як батько: секції `hxlibc-test` друкуються двічі й тест падає. Локально не відтворено (2026-12-28)
- [ ] Під час завершення процесу потоки, що спали в `recv`, прокидаються вже без коду, і ядро пише «faulted with no handler»: пам’ять розбирається раніше, ніж зупиняються потоки
- [ ] `cargo xtask test --arch riscv64` падає з `out of memory for the initrd`: initrd переріс тестові 512 МіБ
- [ ] x86_64 під QEMU TCG (GitHub CI): один раз `hxlibc-test` отримав зіпсований `ymm7` після обробника сигналу («a handler keeps the vectors»). Трамплін і `xsave` ядра виглядають правильно; перевірити перемикання FPU між процесорами стрес-тестом (2026-12-28)
- [ ] `O_NONBLOCK`, спільний між процесами після `fork`; `MSI` мертвого драйвера; асинхронне скасування потоків

## 5. Ініціалізація і сервіси

`hxinit` — PID 1. Простота BSD rc поєднана з наглядом за сервісами і паралельним стартом за
залежностями. Без D-Bus, без бінарних журналів і без розростання на десятки підсистем.

### 5.1 hxinit
- [x] Декларативні сервіси (2026-12-22, [опис](userland/HXPROC.md#hxinit)): блоки `service` у `/etc/hxinit.conf` і додаткові `/etc/hx/services/*.svc` — команда, залежності, політика перезапуску, термінал, час на зупинку; сервіс із помилкою (цикл, невідома залежність) відкидається, решта стартує
- [x] Паралельний запуск за графом залежностей; `oneshot` тримає залежних до успішного завершення
- [x] Нагляд: перезапуск із затримкою 0–0,8 с, що подвоюється, межа шести коротких запусків поспіль, сиріт збирає PID 1
- [x] `hxctl` (`status`, `start`, `stop`, `restart`) через сокет `/var/run/hxinit.sock` з правами `0600`
- [x] Коректне вимкнення: `poweroff`/`reboot`/`halt` зупиняють сервіси від залежних до залежностей (`SIGTERM`, потім `SIGKILL`), решту процесів, записують диски і вимикають машину; `-q` — одразу. `/svc/power` тепер має лише PID 1, `reboot(2)` просить його через сокет, тож право перевіряє система, а не `hxlibc`
- [ ] На x86_64 вимкнення живлення чекає на `hxacpi` (`\_S5`): система зупиняється, пише диски і просить вимкнути комп'ютер
- [ ] Сервіси далі: користувач, capability, квоти пам'яті й CPU; сигнал готовності від сервісу (зараз «запущений» = «готовий»); `hxctl enable`/`disable` (потрібен постійний `/etc`)
- [ ] Старт: монтування за конфігурацією, `/etc/rc.conf`, `getty` на кожен VT
- [ ] Однокористувацький режим (`single`) і аварійна оболонка при невдалому старті, `shutdown` із часом і попередженням
- [ ] Системні сервери (`hxroot.start`) під наглядом: перезапуск драйвера чи сервера, що впав

### 5.2 Журнали
- [ ] `hxlog`: протокол `syslog` (`/dev/log`), текстові журнали в `/var/log` з ротацією, вивід стану сервісів з `hxctl status`
- [ ] Перенесення кільця логів ядра (`DebugLogRead`) у системний журнал; сповіщення про нові записи замість опитування в `hxcon`; читання журналу через capability, а не налагоджувальний виклик (без `debug_syscalls` журнал зараз недоступний user space)

---

## 6. Базовий userland

### 6.1 Оболонка і утиліти
- [x] `hxsh`, перший крок: тимчасова консоль з рядком вводу, вбудованими командами і `run` (замінена справжнім `sh`)
- [x] `hxsh` — POSIX shell (`sh`) на `std` поверх `hxlibc` ([опис](userland/HXSH.md)): повна граматика (конвеєри, списки, `if`/`while`/`until`/`for`/`case`, функції, підоболонки, here-документи), усі розгортання `${…}`, `$(…)`, `$((…))`, поділ полів і глоби; без `fork` — `posix_spawn` з таблицею дескрипторів, підоболонки як клони стану, незовнішні етапи конвеєра й `$(…)` у потоках; керування завданнями (`jobs`, `fg`, `bg`, `wait`, `kill %n`, `^Z`), `trap`, `getopts`, `read`, `umask`; рядок вводу з історією і доповненням Tab; оболонка входу з `/etc/profile`; `/bin/sh` — жорстке посилання в initrd; `cargo xtask system` на всіх трьох архітектурах
- [x] `hxsh`: `alias`/`unalias` (підстановка в парсері за POSIX, зокрема ланцюжок через пропуск у кінці значення), історія у файлі `$HISTFILE`/`$HOME/.sh_history`; `cargo xtask system`
- [x] `hxsh`: `times` (спеціальна вбудована команда POSIX, час процесу з `times(3)`) і `ulimit` (`-a`, `-H`, `-S`, `-c -d -f -n -s -t -v` в одиницях POSIX); `hxlibc` тепер пам'ятає жорстку межу `RLIMIT_NOFILE` (раніше `setrlimit` її приймав, але `getrlimit` завжди віддавав `OPEN_MAX`, тож межу можна було підняти назад); перевірка в `/usr/share/hxutils/test.sh` (`cargo xtask system`)
- [ ] `hxsh` далі: `fc`, обробка пасток посеред вбудованої команди, що чекає на ввід; час дітей у `times` (зараз 0 — потрібне збирання в `hxproc`, разом з `RUSAGE_CHILDREN`); `ulimit` у підоболонці `( … )` змінює межу всього процесу оболонки, бо підоболонки — потоки, а не `fork` (обходиться `sh -c`)
- [ ] Запуск програми під TCG усе ще ~50–75 мс: передача успадкованих дескрипторів (IPC на кожен), створення потоку сигналів `hxlibc` і відкриття образу в `hxproc` — кандидати на пакетування чи ліниве створення
- [x] `hxutils`, перший набір ([опис](userland/HXSH.md#hxutils)) — власні утиліти POSIX на Rust одним multi-call бінарником (рішення власника 2026-12-07: не uutils — вони тягнуть дерево залежностей і повторюють поведінку GNU, а не BSD), 49 назв жорсткими посиланнями в initrd: `ls`, `cp`, `mv`, `rm`, `mkdir`, `rmdir`, `touch`, `chmod`, `chown`, `chgrp`, `stat`, `find`, `cat`, `head`, `tail`, `wc`, `sort`, `uniq`, `cut`, `tr`, `tee`, `grep` (власна VM Pike, BRE/ERE), `printf`, `uname`, `id`, `env`, `date`, `kill`, `poweroff`/`reboot`/`halt` та інші; у `hxlibc` — `uname(3)` і `reboot(2)`; `cargo xtask system` на всіх трьох архітектурах
- [x] `hxutils`: `xargs` (`-0`, `-t`, `-I`, `-n`, `-s`, коди 123–127 як у POSIX) і `od` (`-bcdovx`, `-A`, `-t c|dN|uN|oN|xN`, `*` для повторів); перевірка в `cargo xtask system`
- [x] `hxutils`: `sed` (POSIX: адреси й діапазони, `!`, блоки, `s` з `g`/`N`/`p`/`w`/`I` і `\1`–`\9`, `y`, `a`/`i`/`c`, `n`/`N`/`D`/`P`, буфер `h`/`H`/`g`/`G`/`x`, `b`/`t`/мітки, `q`, `=`, `l`, `r`/`w`; `-n`, `-e`, `-f`, `-E`, `-i[суфікс]`) і `ps` (стиль BSD: `ax`, `aux`, `-e`, `-o поле[=заголовок]`, `-p`, `-U`, через `kern.proc.all`); сценарій `/usr/share/hxutils/test.sh` у `cargo xtask system`
- [x] `hxutils`: `diff` (алгоритм Майерса з вікном на кожен крок; звичайний вивід, `-u`/`-U`, `-c`/`-C`, `-e`, `-q`, `-b`, `-r`; коди 0/1/2 за POSIX) і `more` (сторінки, рядок, пів сторінки, назад, початок/кінець, пошук `/`, команди з термінала на stderr, без термінала — просто копіює); перевірка в `/usr/share/hxutils/test.sh`
- [ ] `hxutils` далі: `pax` (повний ustar з власниками, часом і посиланнями — формат `pantry` для цього надто вузький); у `ps` — термінал процесу (`TT`) і стан сну (зараз `hxproc` дає лише «працює», «зупинений», «зомбі»)
- [x] `vi` і `ex` (POSIX: рухи, оператори, буфери, позначки, `:s`/`:g`, скасування, відновлення розміру), перевірка сценаріями на хості й у `cargo xtask system`
- [ ] Ієрархія файлів у стилі BSD (`hier(7)`): база системи в `/bin`, `/sbin`, `/usr`; сторонній софт окремо в `/usr/local`
- [ ] Сторінки `man` для всіх утиліт і функцій hxlibc

### 6.2 Збірка системи
- [ ] `cargo xtask image`: образ диска з hxboot, ядром і повним userland (GPT, ESP + системний розділ `hxfs`)
- [ ] Самозбірка: clang/lld і Rust працюють усередині HamixOS (довгострокова мета)

### 6.3 ISO і live-система
Поки `hxfs` (розділ 9) не готова, live-образ тримає систему в initrd (cpio), яке повністю вантажиться в RAM;
`system.img` з читанням на вимогу з'являється разом з `hxfs`.

Один файл `hamixos-x86_64.iso` для всього: завантаження з CD/DVD і з флешки (записаної через `dd`),
у BIOS і в UEFI, і готова live-система без встановлення.

- [x] `cargo xtask iso` ([опис](ISO.md)): власний генератор ISO 9660 у xtask (без xorriso), результат у `target/iso`
- [x] Гібридний образ: El Torito для BIOS (hxboot no-emulation) і UEFI (образ FAT з hxboot, ядром і initrd), MBR на початку файлу — той самий `.iso` завантажується з USB
- [x] hxboot: BIOS-завантаження з CD (сектори 2048 байт), графічний режим через VBE з EDID у BIOS. Читання ISO 9660 з плану прибрано: hxboot бере все з образу FAT, на який вказують і El Torito, і MBR, тож другий розбирач формату не потрібен
- [ ] Вміст ISO: hxboot, ядро, initrd з базовими серверами і `system.img` — стиснений образ `hxfs` лише для читання з усією системою
- [ ] Live-корінь за замовчуванням з читанням на вимогу: `system.img` з носія (лише для читання) + записуваний шар у RAM через `unionfs`; зміни зникають після перезавантаження
- [ ] `live=toram`: копіювання `system.img` цілком у RAM при старті, після чого носій можна витягти
- [ ] `live=persist`: записуваний шар на окремому розділі `hxfs` флешки (зміни зберігаються між запусками)
- [ ] Перевірка цілісності образу: хеш `system.img` у підписаному маніфесті, перевірка перед монтуванням
- [ ] Пошук носія з live-системою за міткою тому або UUID (`root=live:LABEL=HAMIXOS`), очікування повільних USB-пристроїв
- [x] Сумісність із Ventoy: `.iso`, що лежить файлом на флешці, довантажується до Nook в UEFI і BIOS (Ventoy 1.1.19 у QEMU, вручну; на справжньому ПК ще не перевірено)
- [x] Live-сеанс без входу ([опис](userland/HXAUTH.md#вхід)): `getty -a live` один раз за завантаження робить `login -f live` (позначка `/var/run/autologin` у tmpfs), обліковий запис `live` у `wheel` з порожнім паролем, `doas` не потрібен; після виходу — звичайний запит імені; `cargo xtask system` на трьох архітектурах
- [x] Безшовний перехід із заставки завантаження в графічний сеанс: зроблено в розділі 8.2 («Живий образ»): `hxgpu` передає екран без очищення, бар доходить до 100 % і зникає, `hxdisplay` плавно змінює знімок кадром Nook; перевірка — крок `nook` у `cargo xtask system`
- [ ] Консольний вхід на окремому віртуальному терміналі поряд із графічним сеансом (потрібні VT у `hxcon` — розділ 2.5)
- [ ] Вибір live чи встановленої системи з конфігурації завантаження (зараз кожен образ — live: `hxinit.conf` образу має `getty -a live`)
- [ ] Встановлювач `hxinstall`: розмітка диска, ESP, `hxfs`, копіювання системи з live-образу, користувач і пароль
- [ ] Перевірка в CI: `cargo xtask test --boot iso` (BIOS і UEFI, як `-cdrom` і як USB-диск)
- [x] ISO для aarch64 і riscv64 (лише UEFI): `cargo xtask test --boot iso` і `iso-usb`, 1 CPU

### 6.4 Пакети і оновлення
- [x] База системи оновлюється через мережу цілком ([опис](userland/HXUPDATE.md)): підписаний список `SYSTEM`, два слоти
  завантаження, незмінна база `/system/<версія>`, злиття `/etc`, відкат. Відхилення від плану: слоти на FAT і каталог на томі
  замість клонів `hxfs`, бо знімків у `hxfs` ще немає. Перевірка — `cargo xtask installed --arch x86_64 --kvm`
- [ ] Оновлення далі: перевірка на aarch64, підпис ядра в `hxboot` і оновлення самого `hxboot`, слоти для BIOS, автоматичний
  відкат після невдалого старту, сторінка Updates у «Налаштуваннях»
- [x] `pantry` — менеджер пакетів для стороннього софту в `/usr/local` ([опис](userland/PANTRY.md)), як у старому
  HamixOS (у плані був `hxpkg`; назву взято за рішенням власника): індекс репозиторію з підписом Ed25519 і
  захистом від відкату (`serial`), SHA-256 і точний розмір кожного архіву, архіви ustar лише з файлами й
  каталогами під `usr/local/`, без setuid, залежності, перевірка конфліктів, запис через тимчасовий файл і
  `rename`, `update`/`search`/`info`/`install`/`remove`/`upgrade`/`list`/`files`/`owner`/`repos`;
  `cargo xtask pantry` збирає підписаний репозиторій, головний — на `hamixfoundation.org/hamixos/pantry`;
  пакети `clicker` (гра Spark на nook-ui, `packages/clicker`) і порт `hello-wayland`; перевірка в
  `cargo xtask system`: підроблений індекс і пошкоджений архів відкидаються, встановлення, повтор, видалення,
  запуск обох програм у Nook
- [ ] `pantry` далі: HTTPS (потрібен TLS у системі), кілька ключів і їх ротація/відкликання, атомарність
  транзакції цілком (зараз кожен файл замінюється атомарно, але збій посеред пакета лишає частину нових
  файлів — потрібен журнал або знімок `hxfs`), стиснення архівів, дельта-оновлення, перевірка вільного місця
  перед встановленням, `pantry verify` (звірка файлів з SHA-256), пакети від звичайного користувача в
  `~/.local`
- [x] Система портів, крок 1 ([опис](userland/PORTS.md)): `cargo xtask port`, рецепти з закріпленим комітом,
  латки в `ports/<назва>`, генерація (`wayland-scanner`, `bison`), крос-збирання `clang` для трьох
  архітектур, установка в `/usr/local` образу; порти `wayland`, `libxkbcommon`, `wayland-protocols`, `havoc`
- [x] Порт `hello-wayland` (клієнт Wayland з Linux без змін, крім латки на `linux/input-event-codes.h`), крок
  `Pixels` перетворює PNG у масив C через `ffmpeg` (новий інструмент хоста для портів); порт з полем
  `package` збирається в пакет `pantry`, а не в initrd
- [ ] Порти далі: meson/cmake як порти, решта портів пакетами замість вбудовування в initrd, кеш джерел; рецепти для clang,
  Rust, редакторів, браузера тощо

---

## 7. Мережа
- [x] `hxnet` — TCP/IP стек на Rust (крейт `hxip`): Ethernet, ARP, IPv4, IPv6 (link-local), ICMP, UDP, TCP, DHCP, DNS; сокети `AF_INET`/`AF_INET6` у `hxlibc` через протокол `hxnet` 1.2; перевірка TCP і UDP з хостом у `cargo xtask system` (пункт розділу 7 не був позначений, хоча стек уже працював — виправлено 2026-12-12)
- [ ] Мережа далі: `/etc/resolv.conf` і DNS через `getaddrinfo` для імен поза `/etc/hosts` (перевірити й описати), кілька інтерфейсів, маршрутизація, документ `docs/userland/HXNET.md`
- [x] Драйвери дротових карт, крок 1 ([опис](DRIVERS.md#дротові-мережеві-карти)): virtio-net, Intel e1000/e1000e/igb;
  спільний крейт `hxnic` з моделлю ворожої карти на хості; `cargo xtask system --net e1000|e1000e|igb`
- [x] `hxdev` обходить шини за PCI-PCI мостами, будить пристрій з D3 і вимикає ASPM мережевим картам
- [x] DHCP починає спочатку, коли з'являється лінк: раніше перший запит губився, доки карта узгоджувала швидкість
- [ ] Intel igc та I217–I219, Realtek RTL8169/8168/8125: код і тести на моделі є, на справжньому залізі не запускалися
  (QEMU таких карт не емулює)
- [ ] Orange Pi Zero 2W ([опис](ORANGE_PI_ZERO_2W.md)): на платі працюють картка, HDMI (вмикає `hxboot`), клавіатура, Ethernet
  (EMAC1), консоль через USB-C і Nook (перевірено 2026-12-26). Далі: звук HDMI, переривання замість опитування, Wi-Fi
- [ ] Протокол `hxnetdev` (кільця пакетів у спільній пам'яті), драйвер в окремому процесі; пакетний фільтр (за зразком `pf`)
- [x] Wi-Fi, стек ([опис](userland/HXNET_WIFI.md)): крейт `hxwlan` (802.11, WPA2-Personal), `hxnet` 1.10, `wlanctl`, відомі
  мережі, список і пароль у «Налаштуваннях»; `cargo xtask system --arch x86_64 --kvm --net radio` з моделлю радіо.
  Відхилення від плану: стек власний, а не `mac80211`, бо для WPA2 вистачає малого крейта без коду GPL-2.0-only
- [ ] Wi-Fi, драйвер Atheros AR9285: код і тести на моделі є, на справжній карті не запускався
- [ ] Wi-Fi далі: UWE5622 через SDIO (Orange Pi Zero 2W), WPA3-SAE і 802.11w, 802.11n, автоматичне перемикання з
  кабелем, список мереж на панелі Nook, перевірка на aarch64
- [ ] Wi-Fi: драйвери `iwlwifi`/`mt76`/`rtw89` через `hxlkpi` (етап 6 [DRIVERS.md](DRIVERS.md))
- [x] Утиліти `ifconfig`, `ping` (ICMP-сокети без `root`), `sntp`; інтерфейс `lo0`
- [x] `netstat` (`-a`, `-i`) поверх `sysctl net.sockets` (`struct kinfo_socket`); `hxlibc-test loopback`
- [ ] SSH — пізніше

---

## 8. Графіка і робочий стіл

Етапи: спершу лише графічна консоль (розділ 2.5), далі власне середовище робочого столу **Nook** на Rust без GTK
і Qt. Рішення власника (2026-12-09): робочий стіл називається Nook; системний UI-крейт — `nook-ui-framework`
(замість `hxui`; ім'я обрав власник, тому без префікса `hx`), ним може користуватися будь-яка програма; спершу —
лише фундамент (`hxdraw`, `hxwin`, `hxdisplay`, маршрут вводу), інтерфейс і `hxwayland` — пізніше.
Устрій — гібридний, за планом власника (`sel4_rust_de_wayland_plan.md`, адаптовано під MicroHX):

- **Власний композитор `hxdisplay`** — сервер у user space, що лише складає буфери вікон на екран, керує фокусом,
  курсором і моніторами. Сам нічого не малює, крім курсора й рамки фокусу.
- **Рідний протокол вікон `hxwin`** у `hxproto` (версіонується і перевіряється `proto.snapshot`, як решта).
  Окремі серіалізатори на кшталт `postcard` чи `rkyv` не потрібні: `hxproto` уже дає типізовані повідомлення,
  capability в повідомленнях і кільця спільної пам'яті.
- **Wayland — для чужих програм**, через ізольований міст `hxwayland`, який запускається лише тоді, коли такі
  програми є. Рідні програми й сама оболонка говорять `hxwin` напряму, без Unix-сокетів і перекладу.
- **Оболонка робочого столу** (панель, меню, віконний менеджер) — звичайний клієнт `hxdisplay` з ширшими правами,
  які дає окрема capability, а не «перевірка на root».

Відмінності від початкового плану:
- seL4 → MicroHX: `Frame` і `Notification` capability, `hxproto` замість сирого IPC, пам'ять від `hxmm`;
- musl → `hxlibc` (рішення власника);
- Mesa і LLVM перенесено як порти (на прохання власника), поза базою системи;
- `postcard`/`rkyv`, Slint, tiny-skia, `wayland-rs` — сторонні залежності. Поки дозволу немає, план
  передбачає власні крейти (`hxdraw`, `nook-ui-framework`, свою реалізацію протоколу Wayland). Див. «Відкриті питання».

```text
 рідні програми (nook-ui)   оболонка Nook (nook-ui)     Wayland-програми (hxlibc)
          |  hxwin                |  hxwin + право оболонки     |  Wayland через AF_UNIX
          |                       |                             v
          |                       |                     hxwayland (міст, свій процес)
          v                       v                             |  hxwin
 +---------------------------------------------------------------------------+
 | hxdisplay: буфери вікон -> кадр, фокус, курсор, монітори, маршрут вводу   |
 +---------------------------------------------------------------------------+
          | hxgpu (режими, scanout, flush)            ^ hxinput (клавіатура, миша)
          v                                           |
   simple framebuffer (GOP, ramfb) / virtio-gpu / ...  virtio-input, PS/2, USB HID
```

### 8.1 Графічний стек
- [x] `hxgpu` 1.0: єдиний власник framebuffer від `hxplatform`, буфер кожного клієнта в спільній пам'яті,
  `flush` прямокутників, передача екрана без очищення (новий буфер — копія того, що на екрані), стек `present` з
  поверненням екрана попередньому клієнту при `detach`; бібліотека `Canvas` ([опис](userland/HXGPU.md));
  `cargo xtask system` на всіх трьох архітектурах (пробник забирає й повертає екран, знімок підтверджує консоль)
- [x] virtio-gpu 2D у `hxgpu`: окремий вихід, буфер клієнта — ресурс з backing без копіювання, `SET_SCANOUT`,
  `TRANSFER_TO_HOST_2D` + `RESOURCE_FLUSH` прямокутника; спільний транспорт virtio-PCI і DMA-сторінки винесено в
  `hxdriver` ([опис](userland/HXGPU.md#virtio-gpu-2d)); `cargo xtask system` знімає дисплей virtio-gpu і
  перевіряє малюнок пробника на всіх трьох архітектурах
- [ ] `hxgpu` далі: режими й кілька scanout, курсор, переривання virtio-gpu, виявлення зниклих клієнтів,
  буфери в квоті клієнта (`RESOURCE_CREATE_2D`, `TRANSFER_TO_HOST_2D`,
  `RESOURCE_FLUSH`), однаковий на всіх трьох архітектурах і зручний для тестів у QEMU
- [x] `hxcon` — клієнт `hxgpu`, а не власник framebuffer
- [ ] Перемикання консоль ↔ графіка (`Ctrl+Alt+F1`) з окремою capability на перемикання; клієнт, що втратив
  екран, малює далі у свій буфер (`flush` повертає `NotActive`)
- [x] `hxinput` 1.2: окремий читач (черги клавіш і вказівника) на кожного клієнта за бейджем, стек захоплень
  `grab`/`release` з відпусканням затиснутих клавіш при зміні власника вводу
  ([опис](userland/HXDISPLAY.md#hxinput-12-читачі-й-захоплення))
- [ ] `hxinput` далі (virtio-миша і планшет, USB HID через `hxusb` і концентратор вже є): PS/2; події з часом і послідовним номером в одному впорядкованому потоці з клавішами; кілька клієнтів
  (зараз по одному спостерігачу на потік — маршрут вводу стане справою `hxdisplay`)
- [ ] Розкладки клавіатури в Nook ([опис](userland/NOOK.md#розкладки-клавіатури)): 40 розкладок у `hxkeymap`, мертві клавіші й AltGr,
  до чотирьох вибраних, перемикання комбінацією або з панелі задач, сторінка Keyboard у «Налаштуваннях»; протокол
  `hxwin` 1.11; `hxwayland` складає XKB keymap з тих самих даних. Замість компілятора формату XKB — готові таблиці
  в `hxkeymap`: менше коду розбирає чужі дані, а результат перевіряє `xkbcli`. Пройшло
  `cargo xtask system --desktop` на x86_64; aarch64 ще не перевірено
- [x] Спільні буфери вікон, перший крок: буфер належить `hxdisplay`, пам'ять — шматок Untyped з квоти процесу в
  `hxroot` (`hxgpu::Pool`, так само для буферів `hxgpu`), знищення відкликає фрейми й у клієнта, шматок іде
  повторно; `commit` з прямокутником
- [ ] Спільні буфери вікон далі: буфер належить `hxdisplay` і рахується в квоту клієнта, клієнт отримує фрейми
  на запис (`Bulk` з правом запису), `hxdisplay` читає їх, не боячись, що клієнт відкличе сторінки посеред
  композиції; подвійна буферизація, `commit` з пошкодженими прямокутниками, пул буферів
- [x] `hxdraw` базовий (`userland/draw`): premultiplied ARGB, `over`, прямокутники без переповнення, `Damage`,
  зображення з кроком рядка (`fill`, `outline`, `copy`, `blend`), текст Terminus; тести на хості в `xtask check`
- [ ] `hxdraw` далі: 2D-растеризатор на Rust — заливка й рамки, згладжені криві (Безьє), прозорість (premultiplied
  alpha), градієнти, масштабування зображень, обрізання; текст через `hxfont` (Terminus) і пізніше векторні
  шрифти (власний розбір TrueType/OpenType і хінтинг — окремий пункт); SIMD-шляхи для трьох архітектур
- [ ] Перевірка: `cargo xtask system` малює тестову сцену і порівнює `screendump` з еталоном; бенчмарк
  композиції (кадрів на секунду при N вікнах) у self-test

### 8.2 Композитор і робочий стіл
- [x] Фундамент ([опис](userland/HXDISPLAY.md)): протокол `hxwin` 1.0 (сеанс із власним бейджем, поверхні,
  фрейми буфера, `place`/`show`/`commit`/`destroy`, черга подій з notification); `hxdisplay` складає кадр
  у пошкоджених прямокутниках з прозорістю, z-порядок, фокус за кліком, клавіші лише вікну у фокусі, кнопки
  вікну під курсором, курсор, забирає екран і ввід, поки є видимі вікна, і повертає їх консолі; бібліотека
  клієнта `hxdisplay::client`; `cargo xtask system` (крок `windows`, `hxdisplay-test`) на всіх трьох архітектурах
- [ ] Протокол `hxwin` 1.0: `create_surface`, `buffer(index) -> Cap`, `commit(damage)`, `frame_done` через
  notification (темп кадрів від `hxdisplay`), `configure` (розмір, стан), події вводу кільцем `hxproto` (без
  повідомлення на кожен рух миші), буфер обміну й перетягування — пізніше
- [ ] `hxdisplay` далі: кілька моніторів (складання кадру в пошкоджених областях, z-порядок, фокус клавіатури за кліком, курсор, ввід лише вікну у фокусі й окремі фрейми кожного буфера вже є — «Фундамент» вище), курсор окремим шаром у `hxgpu` (апаратний курсор virtio-gpu)
- [x] Шари поверхонь, перший крок: `hxwin` 1.1 `layer(surface, BACKGROUND|NORMAL)`; фонова поверхня завжди
  під звичайними, клік піднімає її лише в межах шару, показ не забирає фокус у звичайного вікна. Окреме право
  не потрібне: фоновий шар не дає більше, ніж звичайне вікно на весь екран
- [ ] Право оболонки: capability `shell` від `hxinit` (аналог `wlr-layer-shell`) — шари панелей і фону,
  резервування країв екрана, список вікон, керування фокусом і розташуванням; звичайний клієнт її не має
- [x] `nook-ui-framework`, перший крок ([опис](userland/NOOK.md)): CSS-теми як у GTK (селектори з тегами,
  класами, станами й комбінаторами, каскад, змінні `var()`, `@import`, градієнти, тіні, рамки, відступи,
  шрифти), теми `Nook` і `Nook-Dark` у стилі CSS власника, вибір у `/etc/nook.conf`; дерево віджетів
  (`box`, `label` з переносом, `button`, `list` з прокруткою і повзунком, `item`), компоновка рядками й
  стовпцями з `grow`, ввід мишею, коліщатком і клавіатурою (Tab, Enter, стрілки), `AppWindow` поверх `hxwin`;
  нові примітиви `hxdraw` (обрізання, градієнти, м'які тіні); тести на хості
- [x] Новий вигляд Nook за CSS сайту HamixOS (2026-12-22, [опис](userland/NOOK.md)): світлий графіт, м'які
  градієнти, рамки зі світлою гранню, плавні тіні (`hxdraw::soft_shadow`), `text-transform` і `icon-color`; теми
  `Nook` і `Nook-Dark`, а `Meadow` і `Midnight` видалено за рішенням власника
- [x] Теми, другий крок: `border-radius` зі згладженими кутами, рамками й тінями (`hxdraw::Shape`),
  `color-mix()`, `flex-direction: row-reverse`, змінні `--text-scale`/`--density`, опис теми `theme.conf`
  (назва, опис, шпалери за замовчуванням), `preview.svg`, заміна піктограм темою; сітка тем у «Налаштуваннях»; нові контекстні меню з колонкою піктограм і чітким
  підсвічуванням (перевіряється за кольором пікселя в системному тесті); звук запуску Nook (WAV через
  `hxaudio`)
- [ ] Нестабільне завантаження в системному тесті (2026-12-11, приблизно 2 з 5 прогонів на x86_64 KVM):
  якщо `hxgpu-probe` забирає екран раніше, ніж `hxinit` надсилає `boot_progress` до `hxcon`, `hxinit` більше
  нічого не друкує і shell не з'являється. Підозра на блокування `display` у `hxcon` під час чужого показу
  екрана; треба відтворити з `--gdbstub` і виправити
- [ ] `hxaudio` у простої: потік virtio-sound працює завжди — 100 періодів за секунду. Тиша вже не мікшується
  (`render` лише заповнює період нулями, коли немає жодного потоку), але переривання лишаються; краще
  зупиняти PCM (`PCM_STOP`) після кількох тихих періодів і запускати знову з першим потоком
- [ ] `nook-ui-framework` далі: поля вводу з редагуванням UTF-8, меню, перенос рядків у компоновці
  (`flex-wrap`) замість сітки з фіксованою кількістю колонок, `calc()`/відсотки, переходи й анімації CSS, векторні шрифти й масштаб HiDPI, спільне з `hxcon` визначення розкладки клавіш замість кодів evdev
- [ ] `hxdm`: менеджер входу (greeter) — лише у встановленій системі; клієнт `hxdisplay` з правом запускати
  сеанс від імені користувача (перевірка пароля через `hxauth`), після входу передає екран сеансу Nook. У live
  його немає: там автоматичний вхід користувача `live` (розділ 6), заставка переходить просто в Nook зі
  встановлювачем
- [x] Живий образ: `hxinit` з модифікатором `graphical` тримає заставку, поки живе графічний сеанс, і показує
  консоль, якщо сеанс упав; `boot_handoff` (`hxcon` 1.3): бар доходить до 100 % і зникає, лишається логотип;
  `hxdisplay` робить перехід «затемнення знімка → поява Nook»; оболонка `nook` зі згенерованими шпалерами
  «Nook Dusk» на фоновому шарі (`hxwin` 1.1 `layer`) і вихід `Ctrl+Alt+Backspace`; `nook-welcome` (мова —
  поки English, `Try`, вимкнена `Install`); крок `nook` у `cargo xtask system`
  ([опис](userland/NOOK.md#живий-образ-від-заставки-до-nook))
- [x] Робочий стіл Nook ([опис](userland/NOOK.md#робочий-стіл)): піктограми з `~/Desktop` (програми з
  `.desktop`, теки, файли), вибір, подвійний клік, контекстне меню в стилі `overlays.css` власника (нова тека,
  новий документ, термінал тут, шпалери, параметри; відкрити, перейменувати, видалити), перейменування на місці;
  три палітри шпалер; годинник 24/12 год; крок у `cargo xtask system`
- [x] `nook-settings` ([опис](userland/NOOK.md#параметри)): бічна панель і картки в стилі `layout.css`,
  теми й шпалери з мініатюрами, перемикачі робочого столу, «Про систему»
- [x] Nook, крок 2 ([опис](userland/NOOK.md#що-вміє-nook-ui-крок-2)): програми — окремі крейти
  `userland/nook/apps/<назва>` з `data/`; 20 нових можливостей `nook-ui` (верхні меню, компактні контекстні меню,
  курсор за об'єктом з тонким налаштуванням у CSS і коді, підказки, діалоги, буфер обміну, поля, прапорці,
  повзунки, вкладки, панелі інструментів, згортання й розгортання, Super+↑/↓); панель задач на `hxwin` 1.5
  (заголовки, згортання, роль менеджера, список вікон, `activate`); `cargo xtask system` на трьох архітектурах
- [ ] Оболонка Nook далі: жива зміна розміру (зараз нова поверхня після відпускання кнопки), копіювання в
  Терміналі, роль менеджера вікон як capability від запускача сеансу (зараз — перший, хто попросив),
  тайлінг, власні шпалери (потрібен розбір PNG/JPEG у `hxdraw`), перетягування
  піктограм; встановлювач для кнопки `Install`; інші мови у вікні привітання (потрібні переклади й шрифт з
  ширшим покриттям). `hxdisplay` не прибирає вікна клієнта, що впав
- [x] Автоповтор клавіш на всіх клавіатурах ([опис](userland/USB.md)): концентратор `hxinput` повторює і для virtio-клавіатури, повтори самого пристрою відкидає (затиснутий Backspace у текстових полях і терміналі раніше не повторювався); крок `held_backspace` у `cargo xtask system`
- [x] Власне обличчя Nook ([опис](userland/NOOK.md#теми-на-css)): графітові заголовок активного вікна, панель і шапка меню, смуга-«грань» з логотипа, вибране позначається «закладкою», шпалери `Facets`/`Graphite` за мотивом логотипа (за замовчуванням `Facets`)
- [x] `cargo xtask system` на KVM стабільний у кроках Nook: другий клік по «Пуску» менш ніж за 450 мс `nook-ui-framework` вважав подвійним і віддавав `Activated` замість `Clicked` (тепер подвійний клік — лише для елементів `Item`), `Ui::remove_children` скидав натиснуту кнопку всього вікна, тож клік по «Пуску» під час оновлення панелі завдань губився (тепер скидаються лише вузли, яких більше немає в дереві), `nook-notepad` друкує «asking to save» після показу діалогу, тест чекає, поки вікно Wayland-клієнта зникне, перш ніж друкувати в термінал
- [ ] Один раз із шести запусків `cargo xtask system --kvm` (2026-12-10) `hxinit` не стартував: журнал обривається після `hxgpu-probe: second output shows the pattern`, `hxproc` уже запущено. 2026-12-11 відтворилось ще раз (1 з 4 запусків) з новими рядками журналу: `hxproc` друкує «bin/hxinit started as pid 1», а `hxinit` не доходить до «N commands, reaching the console», тож зависання — у перших запитах `hxinit` (`connect` і `getpid` до `hxproc`, читання `/etc/hxinit.conf` через `hxvfs`, `notify`); далі — журнал на кожен із цих кроків
- [ ] Оновлення вигляду Nook ([опис](userland/NOOK.md#анімації)): Classic Dark за замовчуванням, меню й інструменти в заголовку вікна, мінімальна панель з піктограмами вікон (`hxwin` 1.9: `identify`/`identity`), прозорі піктограми столу, звичайний курсор над кнопками, CSS `transition` і `text-shadow`, поява вікон і меню; виправлено запуск програм подвійним кліком зі столу. Код і тести оновлено, лишилося прогнати `check`, тести на хості й `cargo xtask system` на трьох архітектурах
- [ ] Nook перед випуском ([опис](userland/NOOK.md#вікна-й-стільниці)): нові «Налаштування», сторінки Animations і Mouse & Touchpad,
  прокрутка з інерцією й пружним краєм, три стилі анімацій і їх вимкнення, віртуальні стільниці з оглядом і перетягуванням вікон, Alt+Tab, примагнічення
  вікон, повний екран для всіх програм разом із Wayland, меню в стилі Classic, теми Walnut (типова), Slate та Ink & Paper
- [ ] Тачпади на залізі: Precision Touchpad через USB (`hxhid`) і Synaptics через PS/2 мають лише тести на хості, бо QEMU їх не
  емулює; потрібна перевірка на ноутбуці
- [ ] Тачпади I2C-HID (більшість сучасних ноутбуків): контролер I2C DesignWare, GPIO-переривання й опис з ACPI
- [ ] Вікно у фоні переходить на нову тему лише після отримання фокуса: потрібна подія зміни теми для всіх вікон
- [ ] Автоматична перевірка живого переходу «заставка → Nook» (знімки екрана в `cargo xtask system` з живим
  `hxinit.conf`); зараз системний тест бере консольний варіант конфігурації
- [x] Графічний термінал `nook-terminal` ([опис](userland/NOOK.md#термінал)) на `/dev/ptmx`, перемальовування
  лише змінених рядків
- [x] `nook-files` ([опис](userland/NOOK.md#files)): верхнє меню File/Edit/View/Go/Help, панель інструментів з
  історією, бічна панель місць, контекстні меню файлу й порожнього місця, перейменування, видалення з
  підтвердженням, вирізати/копіювати/вставити (рекурсивно, без перезапису), приховані файли, запуск `.desktop`;
  крок `files` у `cargo xtask system` (нова тека, перейменування, обидва контекстні меню, вхід у теку через меню)
- [x] Файловий діалог `nook-ui` ([опис](userland/NOOK.md#що-вміє-nook-ui-крок-2)): `AppWindow::choose_file`
  (Open, Save, Folder) → `Response::Dialog` + `take_chosen_file`; «Open…» і «Save As…» у Notepad
- [x] `nook-dialog` ([опис](userland/NOOK.md#nook-dialog-меню-й-діалоги-для-програм-без-nook-ui)): ті самі меню й
  файлові діалоги для програм без `nook-ui` (C, Wayland, скрипти) через stdout, як `zenity`; `hxwin` 1.6
  `pointer()` для меню під курсором; крок `dialogs` у `cargo xtask system` (збереження, вибір пункту меню)
- [ ] Файловий діалог: фільтри за типом, створення теки з діалогу, перегляд мініатюр; `nook-dialog` для
  Wayland-клієнтів поки ставить діалог по центру екрана (Wayland не каже глобальних координат вікна)
- [ ] Files: кілька вибраних елементів, перетягування, колонки (розмір, дата), кошик замість остаточного
  видалення, «Open With» за MIME-типами
- [ ] Переглядач зображень (потрібен розбір PNG/JPEG у `hxdraw`)
- [x] `hxnet` замінює спостерігача `poll` того самого дескриптора, а не будить витісненого (як `hxvfs` і `hxcon`)
- [x] `hxwayland`, крок 1 ([опис](userland/HXWAYLAND.md)): окремий процес, власна реалізація wire-формату
  (`hxwayland-wire` з тестами на хості), `wl_display`, `wl_registry`, `wl_compositor`, `wl_shm`, `wl_seat`,
  `wl_output`, `xdg_wm_base`/`xdg_toplevel`; запуск оболонкою Nook за першим з'єднанням, `XDG_RUNTIME_DIR` і `WAYLAND_DISPLAY` у
  сеансі; розкладка XKB v1; тест `hxwayland-test` на C без libwayland у `cargo xtask system`. Відхилення від плану: кадр
  копіюється у вікно `hxwin`, а не віддається фреймами без копіювання (див. «Чого ще немає» в описі)
- [x] `hxwayland`, крок 2 — вікна без переходу ([опис](userland/HXWAYLAND.md#вікна-без-переходу)): кожне
  `xdg_toplevel` живе в `AppWindow` Nook (рамка й кнопки теми, тінь, зміна розміру, розгортання, згортання,
  Super+↑/↓), `configure` з розміром вмісту і станами `activated`/`maximized`, `close` з кнопки, `move`/`resize`/
  `set_maximized`/`set_minimized` від клієнта; `zxdg_decoration_manager_v1` (завжди `server_side`);
  курсори клієнта (`wp_cursor_shape_manager_v1`, `set_cursor`) над вмістом і курсори Nook над рамкою; `xdg_popup`
  з позиціонером (прив'язка, напрям, зсув, `flip`, межі екрана), `grab` і `popup_done`, `reposition`
  (`xdg_wm_base` 3); `wl_subcompositor` зі складанням підповерхонь; буфер обміну `wl_data_device_manager` 3 у
  обидва боки через канали без блокування; `hxwayland-test` перевіряє все це в `cargo xtask system`
- [ ] `hxwayland` далі: зображення курсора з поверхні клієнта (потрібна підтримка в `hxdisplay`),
  `set_window_geometry`, мінімальний/максимальний розмір, синхронні підповерхні, перетягування,
  `wp_viewporter`, кілька виходів, інші розкладки xkb, кадри без копіювання
- [x] Порт термінала havoc ([опис](userland/PORTS.md#havoc)) на `hxwayland` з портами `libwayland-client`
  (без libffi), `libxkbcommon` і `wayland-protocols`; `cargo xtask system --ports` на трьох архітектурах.
  Відхилення: замість foot (план) — havoc на прохання власника; `epoll`, `signalfd`, `timerfd`,
  `eventfd` і `fork` уже є, foot чекає на `fontconfig`, `freetype`, `pixman`, `fcft` і порти на meson
- [x] Порт fastfetch 2.72.0 ([опис](userland/PORTS.md#fastfetch)): платформа `__HAMIXOS__` (відомості через
  `sysctl` як на FreeBSD, свої OS/init/дисплей/диск/процеси), логотип HamixOS півблоками з `logo.svg`,
  налаштування `/etc/xdg/fastfetch/config.jsonc`; рецепти портів отримали вбудовування файлів у шаблони,
  генерацію заголовка з текстів, власні прапорці компілятора і додаткові файли; `cargo xtask system --ports`
  (консоль і `nook-terminal`)
- [x] Печатки `memfd` ([опис](userland/HXVFS.md#печатки)): `MFD_ALLOW_SEALING`, `F_ADD_SEALS`, `F_SEAL_*`; `hxwayland` забороняє зменшувати файл пулу
  (`hold_size`), тож клієнт не може обвалити композитор; межі на клієнта — пам'ять, непрочитані відповіді, передачі
  буфера обміну ([опис](userland/HXWAYLAND.md#захист-від-клієнтів)); `hxlibc-test seals`, `hxwayland-test`
- [ ] Апаратне прискорення, поступово: (1) OpenGL/Vulkan програмно — Vulkan через `lavapipe` уже є (розділ 1.13),
  лишився OpenGL (`llvmpipe` + EGL на Wayland: потрібні `wayland-server` для EGL і `libdrm`-заглушка); (2) virtio-gpu 3D (VirGL, Venus) — прискорення
  через хост у QEMU; (3) драйвер справжнього GPU (`amdgpu`, `i915`/`xe`) — джерела Linux DRM під MIT в окремому
  процесі з шаром `hxlkpi` і IOMMU, протоколи `hxkms` і `hxdrm` (план — [DRIVERS.md](DRIVERS.md), етапи 3–5)
- [ ] `hxlkpi`: шар внутрішнього API ядра Linux на Rust з C ABI (пам'ять, блокування, `workqueue`, таймери, PCI,
  DMA через `IoSpace`, IRQ, прошивки), скрипт імпорту джерел Linux LTS з перевіркою SPDX (сумісність з GPL —
  власник дозволив драйвери будь-якої ліцензії, проєкт буде під GPL); перший драйвер — Linux `virtio-gpu` у QEMU

### 8.3 Звук
- [x] Звук: `hxaudio` з драйвером virtio-sound (PCM, переривання), мікшування кількох потоків з перетворенням частоти, протокол `hxaudio` і OSS-сумісний `/dev/dsp` у `hxlibc` (`<sys/soundcard.h>`); звук запуску Nook; тест `sound` у `hxlibc-test` на трьох архітектурах (пункт позначено 2026-12-17)
- [ ] Драйвер Intel HDA (кодеки Realtek/Conexant/IDT, віджети й шляхи), перевірка на реальному залізі

### 8.4 Браузер
- [ ] Ізоляція сайтів: процес на сайт, яким керує `nook-browser`, а `hxweb-fetch` бере сайт запиту від нього, а не від
  процесу сторінки
- [ ] Повний Public Suffix List (дані під MPL-2.0 — потрібна згода власника), HSTS між вкладками й перезапусками,
  відкликання сертифікатів
- [x] Fuzz-тести (`hxweb-fuzz`, `hxweb-net`): картинки, `gzip`/`br`, X.509, HTML/CSS, JavaScript, HTTP і повідомлення між
  процесами; знайдено й виправлено переповнення в JPEG і WebP. Рукостискання TLS ще не покрите
- [x] Швидкість оновлення сторінки: часткова перерозкладка. Зміну самих кольорів, фону й тіней не розкладають, а після зміни
  тексту, вузлів чи розмірів перераховуються лише зачеплені гілки
- [ ] Паралельні малювання сцени й стилі (зараз кілька потоків має лише програмний WebGL)
- [x] `nook-browser` ([опис](../browser/docs/BROWSER.md)): процес на вкладку без файлів і мережі, окремий процес мережі, власні
  TLS 1.3, HTTP/1.1, HTML, CSS (flex, grid, таблиці, float), PNG/JPEG/GIF/SVG, форми й JavaScript з DOM; крок `browser`
  у `cargo xtask system --desktop`
- [x] `nook-browser`: модальний `<dialog>`, подія `contextmenu`, `input type=file` (також тека), `a[download]` і відповіді
  `attachment`; перевірено тестами рушія і на сайті HXCloud у знімках (вікна HamixOS і Linux із діалогом вручну ще не проходили)
- [ ] Браузер: кілька файлів у діалозі на HamixOS, перетягування файлів із файлового менеджера, `multipart` для звичайних форм
- [x] Важкі сайти: TLS 1.2, ES-модулі, WebP, `BigInt`, Shadow DOM, частковий перерахунок стилів; перевірено на YouTube,
  Reddit, BBC, Steam, The Guardian, GitHub і fsf.org
- [x] Нестача пам'яті: фонові вкладки засинають, вкладка після збою запускається сама; `hxswap` більше не падає, коли
  не може виділити пам'ять для свого обліку
- [x] `cargo xtask nook-browser-linux`: браузер у вікні Wayland на Linux (`browser/linux`, вікно — `browser/wayland`)
- [x] Новий інтерфейс вікна Linux ([опис](../browser/docs/BROWSER.md#вікно-wayland)): вкладки в заголовку, головне й контекстні меню,
  закладки, історія, підказки адрес, пошук, масштаб, повний екран, теми; з боку Wayland — розкладка композитора, дробовий
  масштаб, плавний тачпад, тінь; перевірено тестами `nook-browser-linux` і знімками в headless labwc (2026-12-30)
- [ ] Спільне вікно Wayland ([опис](../browser/docs/BROWSER.md#вікно-wayland)): крейт `nook-browser-wayland` для Linux і HamixOS,
  `nook-browser --wayland` у HamixOS, тема й акцент системи змінюються наживо. Крок тесту (вікно, акцент, клавіатура, закриття)
  пройшов на x86_64; aarch64 ще не перевірено
- [ ] Вікно HamixOS (`nook_ui`) з функціями вікна Wayland ([опис](../browser/docs/BROWSER.md#вікно-hamixos)): спільні меню,
  закладки, історія, підказки, пошук і масштаб у `nook-browser-core`, повний екран у `AppWindow::set_fullscreen`.
  Закладка, масштаб, пошук, повний екран, підказки й меню пройшли в тесті робочого столу на x86_64; aarch64 ще не перевірено
- [x] «Назад» до відповіді на надіслану форму показує збережену відповідь і не надсилає форму вдруге (до 8 відповідей, 4 МіБ на
  вкладку); перевірено тестом рушія і пошуком DuckDuckGo на Linux
- [ ] Оновлення сторінки, отриманої з форми: спитати дозволу й надіслати форму ще раз (зараз відкривається сама адреса)
- [ ] Вікно Linux далі: мертві клавіші й `text-input-v3`, перетягування файлів, відновлення вкладок після перезапуску, перевірка в GNOME
  і KDE руками
- [x] TLS на Linux — `rustls` з `aws-lc-rs` замість власного (рішення 2026-12-30: перевірений код безпечніший); перевірено
  `cargo test -p hxweb-tls -p hxweb-net` і справжніми сайтами
- [ ] TLS у HamixOS — той самий `rustls`: зібрати `aws-lc` для `*-unknown-hamixos` або дати `rustls` власний постачальник криптографії
  без залежності часу від секретів; доти в HamixOS лишається власний `hxweb-tls::own`
- [ ] Перевірити в HamixOS у QEMU: brotli, попередній запит CORS, вебшрифти, `transform`, плавні анімації, `@container`, Worker, WebGL
  на процесорі (`hxweb-gl`); код є, перевірено на Linux
- [ ] WebGL: framebuffer'и, `readPixels`, текстури з `<video>`, WebGL 2 (кубічні текстури, mip-рівні й текстури з `<img>` є,
  перевірено на Linux з Intel HD 520)
- [ ] `canvas` 2D: код є, перевірено на Linux; лишилися тести й запуск у HamixOS
- [ ] Тести для змін грудня 2026: `canvas` 2D, порядок `document.write`, `Painted`/`Visible`, `hxweb-gpu` з кубічною текстурою
- [x] Відео й звук у HamixOS: порти `ffmpeg` і `hxweb-media` (декодування процесором; перевірено в QEMU на x86_64 і aarch64)
- [ ] AV1 і апаратне декодування в HamixOS (на Linux є VA-API)
- [ ] Пісочниця для рушія в `hxweb-processes` на Linux: код є (`hxweb-sandbox`: seccomp, Landlock, межа пам'яті); лишилася перевірка у
  справжньому вікні Wayland
- [ ] YouTube: ряд Shorts збоку завузький; пропуск реклами не перевірено на справжній рекламі
- [ ] Мережа: HTTP/2, `WebSocket`, постійні cookies і `localStorage`
- [ ] Рушій: шрифти інших писемностей, кернінг
- [ ] Перерахунок стилів для `:has` лише в потрібних гілках: код є, перевірено на YouTube у Linux; лишилися тести
- [x] Часткова розкладка: гілки, у яких нічого не змінилося, беруть розміри й рядки з попередньої розкладки
  (`layout/reuse.rs`), а самі рамки цих гілок переносяться цілими (`layout/past.rs`); 14 тис. рамок: 32 → 7 мс на зміну; тест `a_patched_layout_equals_a_new_one` порівнює 2400 випадкових змін
  з повною розкладкою
- [ ] Список малювання після кожної зміни будується заново (на ~12 тис. вузлів близько 5 мс)
- [ ] Пам'ять сторінки: обчислений стиль займає близько 1 КБ (на статті Вікіпедії близько 12 МБ зі ~107 МБ живих
  даних); рідкісні групи властивостей (сітка, колонки, таблиці) варто винести за `Rc`
- [ ] Пам'ять сторінки GitHub: пік близько 310 МБ, живих даних близько 250 МБ; зокрема таблиця об'єктів JavaScript
  подвоюється суцільним шматком (32 МБ за крок, запис 128 байт), а мережевий кеш тримає близько 10 МБ
- [ ] Растеризація вікна кількома потоками
- [ ] Компілятор JavaScript у машинний код в окремому процесі поряд з інтерпретатором ([проєкт](../browser/docs/JIT.md))
- [ ] Speedometer 3: усі 31 набір виконуються без помилок, коли кроки запущено всередині сторінки набору; офіційний
  запускач потребує доступу до DOM рамки того самого походження (`contentDocument`), а кожна рамка зараз — окрема
  віртуальна машина. Потрібні спільна машина з окремими глобальними об'єктами (realms)
- [ ] Ефекти, які рушій малює не так, як Firefox: `mask-image` з картинкою поверх градієнтного тла (елемент зникає),
  `background-clip: text` з градієнтом (один колір), `clip-path: path()`, `foreignObject` усередині SVG
- [ ] Елемент під мишею, прибраний зі сторінки, лишає предкам оформлення `:hover`, доки миша не зрушить над ними
- [ ] Режим ШІ в Google: відповідь завершується помилкою; потрібен журнал сторінки (`NOOK_CONSOLE=1`)
- [ ] Інтерпретатор JavaScript: порівняно з V8 без JIT `forEach` повільніший в 11 разів, `arguments` у 6, створення
  замикань у 4,5 раза; збирання сміття забирає лише 5–15% цього часу
- [x] Linux x86_64: гарячі числові цикли JavaScript компілює окремий процес (`browser/jit`, `browser/docs/JIT.md`);
  перевірено `cargo test -p hxweb-jit` і запуском браузера в headless labwc
- [x] Ефекти (розмиття, тіні, градієнти, поворот, заокруглені картинки) малюються рядками й кількома ядрами; виміри —
  `cargo run --release -p hxweb-scene --features threads --example effects`
- [ ] Малювання сторінок через GPU: вікно Linux говорить із Wayland власним протоколом, тож потрібна передача dmabuf
- [ ] JIT: елементи масивів і властивості, виклики, замкнені змінні, aarch64, перемикач у налаштуваннях, fuzz проти
  інтерпретатора; HamixOS потребує права виконання в capability (зміна ABI ядра)
- [ ] YouTube: BotGuard у браузері не отримує токен програвача, і відео зупиняється приблизно через 40 секунд. Прямий
  `eval` уже є, але цього не досить; тестовий виклик поза сайтом не дає мінтера навіть у Firefox
- [ ] Черга мережі (`hxweb-net::pool`), кеш для `fetch`, заокруглений `overflow`, повний `getComputedStyle`: код є, лишилися тести
- [ ] YouTube без входу: сервер зупиняє відео приблизно через хвилину (`spsrejectfailure`); у Firefox без вікна з тієї самої
  мережі так само, причину остаточно не встановлено
- [ ] Reddit: стрічка r/linux і сторінка допису з коментарями малюються (знімки в Linux, 2026-12-30); прокрутку не
  перевірено; Spotify і Twitch показують лише каркас; `import()` зі звичайного
  скрипту губить nonce
- [ ] Картинки AVIF не декодуються: деякі CDN (comfy.ua) обирають формат за `User-Agent`, і на місці картинок порожньо
- [ ] Ізоляція: новий процес вкладки при переході на інший сайт
- [ ] Програма в HamixOS: закладки, історія, пошук на сторінці й масштаб, як у вікні Linux

---

## 9. Файлова система hxfs

Наступниця `hext` зі старого HamixOS. Hext була надбудовою над ext2 з журналом і мала проблеми, які
hxfs не має успадкувати:
- великі зміни ділилися на кілька транзакцій, тож збій посередині лишав частково застосований стан;
- контрольні суми були лише в журналі, тихе пошкодження метаданих і даних не виявлялося;
- зміна файлу переписувала його повністю, а при монтуванні все дерево читалося в пам'ять;
- лінійні каталоги, 32-бітні номери блоків і час (2038), непрямі блоки замість extent'ів;
- розбір недовіреного диска (флешки) відбувався в ядрі, тому помилка в розборі ставала дірою в ядрі.

hxfs — нова copy-on-write ФС без сумісності з ext2. Старі образи hext переносяться окремим
інструментом.

### 9.1 Формат і цілісність
- [x] Copy-on-write: живі дані і метадані ніколи не перезаписуються на місці; стан ФС завжди узгоджений, `fsck` при старті не потрібен
- [x] Атомарний коміт: нові вузли дерев → бар'єр (flush) → запис суперблока з наступним номером покоління і контрольною сумою в кільце з кількох копій → бар'єр; при монтуванні береться найновіший цілий суперблок
- [x] Транзакція завжди атомарна незалежно від розміру (немає меж журналу, які змушують ділити зміни)
- [x] Контрольна сума кожного вузла в батьківському вказівнику, а кожного блока даних — в extent'і (дерево Меркла): виявлення пошкоджених, обірваних і записаних не туди блоків
- [x] crc32c (таблична, по 8 байтів за крок)
- [ ] Алгоритми сум далі: апаратний crc32c на riscv64 (`Zbc`; на x86_64 і aarch64 є, у три потоки, можливості aarch64 дає запис `CPU_FEATURES`, ABI 2.16), BLAKE3 для режиму перевірки цілісності; власні реалізації
- [x] Метадані у двох копіях на одному диску (`dup`) з автоматичним відновленням з цілої копії
- [ ] `hxfs scrub`: перевірка і лагодження всього тому у фоні (на хості це робить `cargo xtask volume -- check`)
- [x] Запас вільного місця для метаданих, щоб `rm` спрацьовував навіть на повному диску

### 9.2 Структура
- [x] 64-бітні номери блоків, розміри і лічильники; час у наносекундах з 64-бітними секундами
- [x] Одне B+-дерево (ключ `об'єкт, тип, зсув`) для inode, каталогів і extent'ів; вільне місце — бітові карти у двох копіях, які вибирає суперблок (дерево вільного місця змінювало б саме себе під час коміту)
- [x] Каталоги як ключі хеш-дерева: пошук за O(log n); хеш SipHash з випадковим ключем ФС проти атак колізіями імен
- [x] Малі файли і символьні посилання прямо у вузлі дерева (inline)
- [x] Розріджені файли
- [ ] `fallocate`, TRIM/discard звільнених блоків
- [x] Зміна файлу торкається лише змінених extent'ів (без перезапису всього файлу)

### 9.3 Продуктивність
- [x] Групи транзакцій: зміни збираються в RAM і комітяться пакетом (за часом або обсягом)
- [ ] Журнал намірів для `fsync` (як ZIL): швидке підтвердження `fsync` без коміту всієї групи
- [x] Відкладене виділення місця під час запису
- [ ] Кеш сторінок спільно з `hxmm`, читання наперед
- [x] Монтування без обходу тому: читаються суперблоки й індекс вільного місця (один блок на 64 ГіБ), вузли підвантажуються на вимогу
- [ ] Стиснення extent'ів (LZ4, zstd — власні реалізації), зокрема для `system.img` у live-образі

### 9.4 POSIX і функції
- [x] POSIX-семантика: жорсткі й символьні посилання, атомарний `rename`, права, власник, сокети, відкриті видалені файли
- [ ] Пристрої, FIFO і `atime` у `hxfs`
- [ ] Розширені атрибути і ACL у стилі NFSv4 (розділ 3.1)
- [ ] Квоти на користувача і групу
- [ ] Знімки (snapshots) і клони підтомів за O(1) завдяки CoW
- [ ] Середовища завантаження (boot environments, як у FreeBSD + ZFS): оновлення системи в новий клон, вибір у меню hxboot, відкат після невдалого оновлення
- [ ] `hxfs send`/`receive`: інкрементальні резервні копії між знімками
- [ ] Шифрування на рівні каталогів (ChaCha20/AES-XTS, ключ від пароля користувача) — пізніше

### 9.5 Безпека і перевірка
- [ ] Кілька томів: процес `hxfs` на кожен
- [x] `hxfs` — окремий процес у user space: пошкоджений чи зловмисний диск роняє лише свій сервер, а не систему
- [x] Кожна структура з диска перевіряється (межі, типи, суми) до використання; жодної паніки на поганих даних, лише помилка `EIO` і повідомлення в журнал
- [ ] Опції монтування `nodev`, `ro` і їх налаштування з файла (`nosuid` і `noexec` вже є, `/mnt` — `nosuid`)
- [x] Fuzzing розбору образів: 1500 зіпсованих образів у тестах `hxfs-volume` (`cargo xtask check`)
- [ ] Довгий fuzzing з покриттям у CI (`cargo xtask fuzz hxfs`)
- [x] Перевірка стійкості до збоїв: модель, що між кожними двома `flush` губить і обриває записи й перевіряє, що після монтування стан відповідає одному з закомічених (тест `hxfs-volume`)
- [x] Інструменти на хості: `cargo xtask volume -- create|check`
- [ ] Інструменти в системі: `newfs_hxfs` (`mkfs`, потрібні блокові пристрої в devfs), `hxfs check`, `hxfs scrub`, `hxfs resize` (збільшення), `hxfs snapshot`, конвертер образів `hext → hxfs`

---

## Відкриті питання

Рішення, які треба ухвалити власнику проєкту:
- **Ліцензія проєкту** (рішення 2026-12-25): система — GPL-3.0-or-later (`LICENSE`), `hxlibc` і бібліотеки, що
  вбудовуються в програми, — MPL-2.0 (`LICENSES/MPL-2.0.txt`), тож програми для HamixOS можуть бути й закритими. Кожен
  крейт має поле `license`; умови для драйверів Linux — у [DRIVERS.md](DRIVERS.md#рішення-власника-2026-12-25).
- **Гонка на старті `hxproc` → `hxinit` (знайдено 2026-12-09).** Приблизно в одному з чотирьох завантажень
  x86_64 під KVM з 2 CPU `hxproc` запускає `hxinit` («DBG init launched» у діагностиці), але `hxinit` не
  доходить навіть до першого рядка після `proc::Client::connect` + `getpid` — консоль так і не з'являється.
  Підозра — втрачене пробудження в `hxrt::sync::Mutex` чи між потоком `Listener` і `supervise` у `hxproc`.
  Треба відтворити з `--smp 2` і дамп потоків (його поки немає: варто додати відладковий дамп TCB по UART).
- **Залежності в робочому столі.** Чи дозволені сторонні крейти на рівні DE (Slint, tiny-skia, `wayland-rs`/smithay, iced), якщо база системи лишається без залежностей (Mesa `lavapipe` власник попросив перенести — зроблено портом). Поки дозволу немає, розділ 8 планує власні `hxdraw`, `nook-ui-framework` і реалізацію Wayland.
- **Локалі.** Лише `C.UTF-8`, чи також `uk_UA.UTF-8` з українськими форматами дат, сортуванням і перекладами повідомлень.
- **Кластери ядра і сервери** — див. останній пункт 1.13.

