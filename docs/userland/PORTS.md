# Порти — чужі програми для HamixOS

База системи не має сторонніх залежностей, а чужі програми й бібліотеки збираються як **порти**, у стилі
FreeBSD: рецепт фіксує джерело й коміт, латки лежать у репозиторії, а результат іде в `/usr/local`.

## Команди

```sh
cargo xtask port --arch x86_64 -- havoc     # завантажити, залатати й зібрати havoc з усіма залежностями
cargo xtask port --arch x86_64 -- fastfetch # fastfetch з логотипом HamixOS
cargo xtask port --arch x86_64 -- hello-vulkan # libc++, LLVM, Mesa lavapipe і демо Vulkan для Nook
cargo xtask system --arch x86_64 --ports    # системний тест разом із кроками havoc, fastfetch, cxx-test, hello-vulkan
```

Без імені `cargo xtask port` друкує список портів. Зібрані програми лежать у `target/ports/<arch>/root` і
потрапляють в initrd кожного наступного образу цієї архітектури (каталоги створюються самі). Бібліотеки й
заголовки — у `target/ports/<arch>/sysroot`.

## Устрій

- **Рецепти** — `tools/xtask/src/ports.rs`, масив `PORTS`: URL git, тег, **очікуваний коміт** (інший коміт —
  помилка, а не тиха збірка іншого коду), ліцензія, залежності, кроки генерації (`wayland-scanner`,
  `bison`, підстановка `@KEY@` у шаблонах — значення або вміст файлу як рядок C, заголовок з усіх
  `*/*.txt` каталогу як `#define`), список файлів C, каталоги заголовків, визначення, додаткові прапорці
  компілятора, бібліотеки, результат (`Library`, `Program` з місцем установки або `Data` — лише джерело для
  інших портів) і додаткові файли з `ports/<назва>/`, що копіюються в образ (наприклад, налаштування в `/etc`).
- **Латки** — `ports/<назва>/*.patch`, застосовуються `git apply` по порядку одразу після клонування. Там же
  лежить `config.h` порту (як новий файл у латці), тож збірка не залежить від meson чи autotools.
- **Збирання** — той самий `clang` з цілями трьох архітектур, заголовки `hxlibc`, `-std=gnu11 -O2 -w`,
  статичне лінкування `ld.lld` з `libc.a` (як `hxlibc-test`); налагоджувальні дані знімаються.
- **Інструменти хоста**: `git`, `clang`, `ld.lld`, `llvm-ar`, `wayland-scanner`, `bison`, `ffmpeg` (крок `Pixels`:
  PNG → масив пікселів BGRA для C).
- **Пакети**: порт з полем `package` (версія пакета) встановлюється в `target/ports/<arch>/packages/<назва>`, а
  не в initrd; `cargo xtask pantry --ports` кладе його в репозиторій [`pantry`](PANTRY.md).

## Порти

| Порт | Версія | Ліцензія | Латки |
|---|---|---|---|
| `wayland-protocols` | 1.50 (Mesa вимагає ≥ 1.49) | MIT | — (лише XML) |
| `wayland` (`libwayland-client`, `libwayland-cursor`) | 1.23.1 | MIT | без libffi: слухачі викликаються з аргументами-словами (див. нижче); лише клієнт — без `epoll` і `SO_PEERCRED`; `config.h` |
| `libxkbcommon` | 1.7.0 | MIT | `config.h` (типова розкладка `evdev`/`pc105`/`us`, корінь `/usr/share/X11/xkb`) |
| `libressl` (`libtls`, `libssl`, `libcrypto`) | 4.4.1 | ISC, OpenSSL і SSLeay ([текст](../../LICENSES/LibreSSL.txt)); лише для програм без GPL-коду | не встановлює файлів у `/etc/ssl` хоста; можливості процесора aarch64 — через `getauxval` |
| `havoc` | ae9d676 | public domain / MIT | оболонка запускається `openpty` + `posix_spawnp` замість `forkpty` |
| `fastfetch` | 2.72.0 | MIT | платформа `__HAMIXOS__` і логотип HamixOS (див. нижче) |
| `hello-wayland` (пакет) | 14231ae | MIT | `BTN_LEFT` без `linux/input-event-codes.h` |

**libwayland без libffi.** libwayland викликає слухачів подій через `ffi_call`, бо кількість і типи аргументів
відомі лише з сигнатури повідомлення. Аргументи Wayland — тільки цілі 32-біт, `fixed` (теж ціле), вказівники
й дескриптори, жодного `double`, тож латка перетворює кожен аргумент на машинне слово (32-бітні — зі знаковим
розширенням, як вимагає RISC-V LP64) і викликає слухача як функцію з 22 слів. У System V x86_64, AAPCS64 і
RISC-V LP64 зайві аргументи в регістрах і на стеку, які прибирає викликач, слухач просто не читає. Перевірено
havoc на всіх трьох архітектурах.

## havoc

[havoc](https://github.com/ii8/havoc) — мінімальний термінал на Wayland (власний libtsm і вбудований шрифт).
`havoc` у терміналі Nook відкриває вікно через `hxwayland` (заголовок видно на панелі задач), оболонка працює,
введення доходить через розкладку XKB, яку `hxwayland` складає з вибраних у Nook розкладок ([опис](HXWAYLAND.md)). У тесті havoc — четвертий клієнт.
Крок `cargo xtask system --ports`: `havoc` → «client 4 shows "havoc"», `echo hamixos` (знімок `havoc-typed`),
`exit` → «client 4 disconnected».

Вікно havoc отримує рамку Nook від `hxwayland` (заголовок, кнопки, зміна розміру, розгортання), буфер обміну
працює через `wl_data_device_manager`. Курсор з теми Xcursor не показується (файлів теми в образі немає):
поверхня курсора замінюється звичайною стрілкою Nook. `havoc.cfg` не постачається.

## fastfetch

[fastfetch](https://github.com/fastfetch-cli/fastfetch) 2.72.0 — `/usr/local/bin/fastfetch` з типовим виглядом самого
fastfetch: власного файла налаштувань немає, порядок модулів той самий, що в оригіналі, без WM Theme. CMake не потрібен: рецепт перелічує файли сам, `fastfetch_config.h` і `fastfetch_datatext.h` генеруються з
шаблонів (довідка `doc/help.json` вбудовується рядком), `logo_builtin.h` — з `src/logo/ascii/*/*.txt`. Збирається з
`-std=gnu23`, як вимагає fastfetch.

Латка `0001-hamixos-platform.patch` додає платформу `__HAMIXOS__`:

- **Логотип** `src/logo/ascii/h/hamixos.txt` — півблоки (`▀▄█`), згенеровані з `logo.svg` у два кольори
  (`$1` білий, `$2` сірий), перший у `h.inc`.
- **Відомості** беруться з `sysctl` `hxlibc` так само, як на FreeBSD: `cpu_bsd.c` (`hw.model` — рядок бренду з
  `cpuid` на x86_64, ядро з device tree на aarch64/riscv64; `hw.ncpu`), `cpuusage_bsd.c` (`kern.cp_times`),
  `memory_bsd.c` (`hw.physmem`, `vm.stats.vm.v_free_count`), `uptime_bsd.c` (`kern.boottime`), а процеси —
  через `kern.proc.*` і `struct kinfo_proc` (`processing_linux.c`, `processes_hamixos.c`, `top_hamixos.c`).
- **Свої файли**: `os_hamixos.c` (назва й версія з `uname`), `initsystem_hamixos.c` (процес 1 — `hxinit`),
  `displayserver_hamixos.c` (Nook, якщо працює `nook-shell`), `disk_hamixos.c` (`statvfs` для `/`),
  `libc_hamixos.c` (`hxlibc`), `terminalfont_hamixos.c` (шрифт із налаштувань `nook-terminal`, Terminus у `hxcon`);
  GPU — назви з `sysctl hw.gpu.names`, а без них — Mesa lavapipe; пакунки — з бази `pantry`; для OpenGL,
  кодеків, медіа, шрифтів і маршруту за замовчуванням — чесне «не підтримується».
- **Вимкнено** модулі без джерела даних: DNS, OpenGL, Sound, Users, Wallpaper, WM theme; немає `ioctl`
  `SIOCGIFMTU`, тож Local IP без MTU і MAC.

Для порту `hxlibc` отримала `ttyname`/`ttyname_r` (`/dev/pts/N` для псевдотерміналів, `/dev/console` для
`hxcon`), `isascii`/`toascii`, `<paths.h>`, прапорці `IFF_*` у `<net/if.h>`; `<string.h>` підключає
`<strings.h>`, як у FreeBSD. Крок `cargo xtask system --ports`: `fastfetch --pipe` у консолі (назва й версія
системи, ядро MicroHX, `hxinit`, CPU, пам'ять, диск), кольоровий вивід зі знімком `fastfetch` і запуск у
`nook-terminal` зі знімком `fastfetch-nook`.

## C++, LLVM і Mesa

Порти з власною системою збирання описано окремо, у `tools/xtask/src/foreign.rs`: архів з **очікуваною
SHA-256** (`curl` + `hxsign::sha256`), розпакування лише потрібних каталогів, латки з `ports/<дерево>/*.patch`
і збирання через CMake або meson хоста. xtask сам пише `toolchain.cmake`, модуль платформи
`Platform/HamixOS.cmake` і cross-файл meson з `system = 'hamixos'` у `target/ports/<arch>/toolchain`. У
sysroot лежать `libc.a` з `hxlibc` і порожні `libm.a`, `libpthread.a`, `libdl.a`, `librt.a` (усе в одній
`libc`, як у musl і FreeBSD), тож `-lm` і `-pthread` працюють без латок.

| Порт | Версія | Ліцензія | Що збирається |
|---|---|---|---|
| `llvm-runtimes` | 23.1.7 | Apache-2.0 WITH LLVM-exception | статичні libc++, libc++abi, libunwind (abi й unwinder вбудовано в `libc++.a`) |
| `llvm` | 23.1.7 | Apache-2.0 WITH LLVM-exception | лише бібліотеки, потрібні Mesa (замикання залежностей з `LLVMExports.cmake`), ціль — тільки рідна архітектура, без RTTI, винятків і утиліт; `llvm-tblgen` береться з хоста тієї ж версії |
| `mesa` | 26.3.2 | MIT | лише `lavapipe` (`vulkan-drivers=swrast`, `gallium-drivers=` порожньо, `platforms=wayland`), LLVM через підпроєкт `subprojects/llvm` з бібліотеками з cross-файлу |
| `cxx-test` | — | GPL (свій) | перевірка libc++: потоки, `map`, потоки виводу, винятки, глобальні конструктори, `steady_clock`, `std::filesystem` |
| `hello-vulkan` | — | GPL (свій) | вікно Nook (xdg-shell), swapchain через `VK_KHR_wayland_surface`, трикутник, що обертається; `.desktop` і значок; повідомлення — через `syslog` з `LOG_PERROR` (системний журнал і stderr), `--frames N` для тесту |

**Латки LLVM** (`ports/llvm-project`): типова таблиця символів і локаль у стилі newlib у libc++ (`__hamixos__`),
без `catopen`; `<endian.h>` для `llvm/ADT/bit.h`; `Program.inc` без `fork` (`posix_spawn` уже є), `wait4` —
через `waitpid` і `getrusage(RUSAGE_CHILDREN)`; `Path.inc` вважає всі ФС локальними.

**Латки Mesa** (`ports/mesa`): платформа `DETECT_OS_HAMIXOS` (POSIX, `clock_nanosleep`, `pthread_setname_np`,
`getprogname`, загальна пам'ять через `sysconf`), `CLOCK_MONOTONIC_RAW` у Wayland WSI лише там, де він є,
`wayland-server` лише для EGL і GBM, підпроєкт `llvm`. Cross-файл лінкує перевірки meson з `-lc`, інакше
`has_function` вважав наявною будь-яку функцію.

**Без завантажувача Vulkan.** `dlopen` у `hxlibc` поки не підтримує TLS у модулях, а Mesa використовує
`thread_local`, тож `lavapipe` вбудовується статично: з `ninja -t commands` береться остання команда
лінкування `libvulkan_lvp.so`, її входи (`.a`, `.o`, групи) пишуться в `lavapipe.rsp`, і програма лінкує їх
разом із LLVM. Точка входу — `vk_icdGetInstanceProcAddr` замість `vkGetInstanceProcAddr` завантажувача.
Окремий `libvulkan` з ICD — після TLS у `dlopen`.

**Час.** LLVM — найдовше: на 4 ядрах кілька годин (1841 крок), Mesa з `lavapipe` — ще близько пів години, libc++ — хвилин 10.
Будь-яка зміна заголовків `hxlibc` змушує ninja перебудувати весь LLVM, тож уже встановлена залежність
(позначка `.hamixos-installed` у каталозі збирання) не перебудовується, коли збирається порт над нею, як у
FreeBSD. Явна команда `cargo xtask port -- llvm` перебудовує й перевстановлює її.

**Інструменти хоста** для цих портів: `cmake`, `meson`, `ninja`, `llvm-tblgen` 23, `glslangValidator`, `curl`,
`tar`, `wayland-scanner`.

**Лише x86_64.** aarch64 і riscv64 мають ті самі рецепти (ціль LLVM `AArch64`/`RISCV`), але їх не збирали:
кожна архітектура — ще ~3 години LLVM на цій машині. Це записано в ROADMAP як прогалина.

## FFmpeg і плеєр браузера

```sh
cargo xtask port --arch x86_64 -- hxweb-media # FFmpeg і /usr/libexec/hxweb-media, відео й звук у nook-browser
```

| Порт | Версія | Ліцензія | Що зроблено |
|---|---|---|---|
| `ffmpeg` | 9.1 | LGPL-2.1-or-later | статичні бібліотеки лише з декодерами H.264, VP8, VP9, AAC, MP3, Opus, Vorbis, FLAC і PCM |
| `hxweb-media` | з `browser/media` (потрібен `cargo xtask nook-browser`) | GPL-3.0-or-later | окремий процес плеєра, `pledge("stdio audio")`, звук через `/dev/dsp` |

Перевірка: крок браузера в `cargo xtask system --desktop` відтворює короткий ролик, якщо порт зібрано.

## SDL2 і Doom HX Edition

```sh
cargo xtask port --arch x86_64 -- doom-rust-edition # SDL2, Mesa lavapipe і Doom HX Edition для Nook
```

| Порт | Версія | Ліцензія | Що зроблено |
|---|---|---|---|
| `sdl2` | 2.32.10 | Zlib | статична бібліотека, лише Wayland (без libdecor, EGL, OpenGL і Vulkan у самому SDL), звук OSS (`/dev/dsp`); латки нижче |
| `doom-rust-edition` | з `../doom_rust_edition` | GPL-2.0-or-later | рушій на Rust власника з двома рендерерами: програмний через SDL2 і `wgpu` через Vulkan (`lavapipe`); у образі лише shareware `doom1.wad` |

**Латки SDL2** (`ports/sdl2`): програмний framebuffer для Wayland через `wl_shm` (SDL без EGL інакше не
малює вікно), `posix_spawn` замість `fork` для відкриття посилань і `zenity`, `egl` прибрано з обов'язкових
модулів pkg-config Wayland. `pkg-config` бачить лише sysroot порту (`PKG_CONFIG_LIBDIR`), щоб не підхопити
бібліотеки хоста.

**Порти на Cargo.** `System::Cargo` (`tools/xtask/src/rustport.rs`) збирає програму на Rust з каталогу поруч із
репозиторієм: джерело копіюється в `target/ports`, латки `ports/<назва>/*.patch` накладаються на копію,
залежності вендоряться (`cargo vendor --versioned-dirs`) разом із залежностями `std`, а `libc` замінюється
залатаною копією з порту `std` (`[patch.crates-io]`, версія зафіксована `cargo update --precise`). Латки окремих
крейтів лежать у `ports/<назва>/crates/<крейт>-<версія>.patch` (сюди — `target_os = "hamixos"` для
`raw-window-handle` у `sdl2`, константи `RTLD_*` у `libloading`, статично злінкований `lavapipe` замість
`libvulkan.so` у `wgpu-hal`). Збирання — `-Zbuild-std` з ціллю HamixOS, лінкування з бібліотеками sysroot
і `lavapipe.rsp`.

**Дані.** Налаштування й збереження — у `$HOME/.local/share/doom-rust-edition`, WAD і музика шукаються ще в
`/usr/local/share/doom-rust-edition`. В образ іде лише shareware `doom1.wad`. Записаної
музики там немає, бо дозволу поширювати ці записи немає: гра озвучує мелодії з WAD запасним синтезатором. Власні файли
(`music/d_e1m1.ogg` тощо) можна покласти в `/usr/local/share/doom-rust-edition/music`. Комерційний `doom.wad` в образ
теж не потрапляє.

**Латки гри** (`ports/doom-rust-edition`). `0002`: положення текстури в атласі передається у фрагментний шейдер без
інтерполяції (`@interpolate(flat)`). `lavapipe` інтерполює сталу неточно (1023,9999 замість 1024), `i32()`
відкидав дріб, і на стінах та стелі з'являлися чорні й коричневі риски із сусідніх текстур. `0003`: гама й
контраст рахуються раз у палітрі, а не степенем на кожен піксель. У вихідному коді гри цих змін немає.

**Пам'ять.** Initrd з портами важить ~194 МБ і лишається в RAM, тому `cargo xtask system --ports` без `--memory`
запускає машину з 2 ГБ.

**Перевірка** (`cargo xtask system --ports`): для кожного рендерера `doom-rust-edition --renderer sdl|wgpu
-warp 1 1` відкриває вікно, екран змінюється, утримання «вліво» повертає гравця (кадри справді йдуть),
`kill` завершує гру, вікно зникає з панелі задач. Під KVM ще перевіряється запис звуку: у грі немає провалів тиші
посеред звучання.

## Далі

- Кеш завантажених джерел і перевірка без мережі; збирання кількох портів паралельно — ні (машина слабка).
- Порти на meson/cmake без ручного списку файлів, коли з'являться самі meson і cmake як порти.
- Пакети: окремий архів `/usr/local` замість вбудовування в initrd.
