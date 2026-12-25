# Rust `std` для HamixOS

Програми на Rust зі звичайною стандартною бібліотекою (`std::fs`, `std::thread`, `std::sync`, `std::time`,
`std::env`, колекції) збираються під ціль `{arch}-unknown-hamixos` і працюють поверх `hxlibc` на всіх трьох
архітектурах. Це основа для сторонніх Rust-програм: замість переписування під `hxrt` їх можна збирати як є, щойно
вони обходяться тим, що вже вміє `hxlibc`.

## Як це влаштовано

`std` для Unix-подібних систем — це шар над крейтом `libc`. Для HamixOS додано `target_os = "hamixos"` у сам `std`
і в `libc`, а системні виклики дає `hxlibc`. Зміни не потребують власної гілки компілятора: ціль описано
JSON-файлом (`userland/targets/*.json`), а `std` збирається з вихідних кодів через `-Zbuild-std`.

| Що | Де | Призначення |
|---|---|---|
| патч | `userland/std/hamixos.patch` | зміни в `rust-src` (`std`, `backtrace`) і у vendored `libc` 0.2.189 |
| підготовка | `tools/xtask/src/stdport.rs` | копія `rust-src` у `target/std-src`, накладання патча, C-ABI `libc.a` |
| програми | `userland/std` | окремий workspace програм на `std` (`hxstd-test`) |
| лінкування | `userland/std/link` | крейт `hxlibc-link`: build-скрипт підключає `libc.a` і стежить за його змінами |

**Підготовка `std`.** `stdport::prepare` копіює `library` з `rust-src` поточного тулчейна в
`target/std-src/library` і накладає патч (`git apply`). Повторно це робиться лише тоді, коли змінився патч або
версія `rustc` (файл-штамп `target/std-src/hamixos.stamp`). Патч зроблено проти `vendor/libc-0.2.189` з того самого
`rust-src`; якщо новий тулчейн принесе іншу версію `libc`, `xtask` зупиниться з поясненням, і патч треба оновити.

**Збирання без мережі.** `cargo` збирає `std` з `__CARGO_TESTS_ONLY_SRC_ROOT=target/std-src/library`, джерело
crates.io замінено на `vendor/` з `rust-src` (`--config source.crates-io.replace-with`), увімкнено `--offline`.
Залежності `std` (`hashbrown`, `libc` тощо) — ті самі, що постачаються разом із `rust-src`; жодна нова залежність
у систему не додається, а збирання не ходить у мережу.

**`libc.a` лише з C-символами.** `hxcrt` — staticlib, у якому, крім функцій C, є `core`, `alloc`, `hxrt` і
власний обробник паніки. Якщо дати його лінкеру поряд з `std`, Rust-символи двох копій `core` конфліктують.
Тому `xtask` (як relibc у Redox) зливає архів в один об'єкт (`ld.lld -r --whole-archive`), лишає глобальними
лише символи без Rust-манглінгу (`llvm-objcopy --keep-global-symbols`) і пакує назад у
`target/<ціль>/<профіль>/hxlibc/libc.a`. Цей самий архів отримують і програми на C. Файл перезаписується лише
тоді, коли його вміст змінився, а build-скрипт `hxlibc-link` має `rerun-if-changed`, тож програми на `std`
перелінковуються після кожної зміни `hxlibc`, і тільки тоді.

**Що змінено в `std`.**

- `os::hamixos` (`fs::MetadataExt`, `raw`), `os::unix` для hamixos;
- синхронізація (`Mutex`, `Condvar`, `RwLock`, `Once`, паркування потоків) — на futex: `sys/sync/futex/hamixos.rs`
  викликає `hx_futex_wait`/`hx_futex_wake` з `hxlibc`, а не `pthread_mutex`;
- `errno` — `__error()`, як у FreeBSD; `available_parallelism` — `sysconf(_SC_NPROCESSORS_ONLN)`;
- випадкові числа — `arc4random_buf`; аргументи — статичні `argc`/`argv`, як у Linux;
- деструктори `thread_local!` — через ключі `pthread_key_create`, які `hxlibc` викликає при завершенні потоку;
- без `poll` для перевірки дескрипторів 0–2 при старті (лише `fcntl`), `backtrace` — порожній (немає розмотування);
- `current_exe` — через `sysctl`, як у FreeBSD; `thread::set_name` нічого не робить (у потоків поки немає імен);
- `process::Command` — гілка `posix_spawn`, а коли її замало (`uid`, `gid`, `chroot`, `pre_exec`) — `fork` і `exec`: `current_dir` — через
  `posix_spawn_file_actions_addchdir_np` (лінкується напряму, як для musl);
  `FD_CLOEXEC` std ставить через `ioctl(FIOCLEX)`, а `output` читає два канали через `poll` і `O_NONBLOCK`.

**Що змінено в `libc`.** Модуль `unix/hamixos`: типи й структури, що збігаються з заголовками `hxlibc` (`struct
stat`, `dirent`, `termios`, `sigaction`, сокети в стилі BSD з `sa_len`), константи з FreeBSD, оголошення функцій
`hxlibc`, зокрема `hx_futex_wait`/`hx_futex_wake`. `libc` не додає `-lc` сам: бібліотеку підключає `hxlibc-link`.

## Нова програма на `std`

1. Додати крейт у `userland/std` (член workspace) із залежністю `hxlibc-link = { path = "../link" }` і рядком
   `use hxlibc_link as _;` у `main.rs` (без нього `rustc` не підключить крейт, а з ним і `libc.a`).
2. Записати програму в `STD_PROGRAMS` у `tools/xtask/src/userland.rs` — вона потрапить в initrd у `bin/`.

`cargo xtask check` перевіряє ці програми `rustfmt` і `clippy` для трьох архітектур.

## Тест

`hxstd-test` запускається в оболонці під час `cargo xtask system` (`HXSTD-TEST: PASS`) на всіх трьох
архітектурах. Перевіряє:

- оточення: `argv[0]`, `set_var`/`var` з UTF-8, абсолютний `current_dir`, `HashMap`, `available_parallelism`;
- потоки: 4 потоки з `Mutex` по 1000 кроків, значення з `join`, `thread::scope` з `Barrier` і `RwLock`;
- канали: `mpsc` з кількох потоків, `OnceLock` під гонкою;
- очікування: `Condvar::wait_timeout` (таймаут не коротший за запитаний), `wait_while` з повідомленням з іншого
  потоку, `park_timeout`/`unpark`, `sleep`, `SystemTime` після епохи;
- `thread_local!`: деструктор виконується, коли потік завершується;
- `thread_local!`: початкове значення в новому потоці (ловить неправильне зміщення TLS);
- файли: `create_dir_all`, запис UTF-8, `read_to_string`, `metadata`, `seek` і дочитування, `rename`, `read_dir`,
  `canonicalize` з `..` і `.`, `remove_dir_all` (через `openat`, `fdopendir`, `unlinkat`);
- процеси (дитина — `hxlibc-test`): код виходу 7 через `status`, `output` з stdout дитини, змінна оточення для
  дитини, `spawn` з каналами на stdin/stdout і `wait_with_output`, `Stdio::null`, `NotFound` для неіснуючої
  програми, `current_dir` (дитина друкує `/tmp`).

## Чого ще немає

- `Command::uid`/`gid`, `pre_exec`, `process_group` з новою сесією; дитина не успадковує маску сигналів батька.
- `std::net`: немає сокетів (ROADMAP 4.4 і 7).
- Розмотування стеку і `backtrace` (`panic = "abort"`), імена потоків.
- Збирання тестів `cargo test` для цілі hamixos.
- Внесення цілі в upstream Rust і `libc` — пізніше, коли ABI `hxlibc` устоїться.
