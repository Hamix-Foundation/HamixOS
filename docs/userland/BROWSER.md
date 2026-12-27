# nook-browser — веббраузер

Власний браузер без сторонніх бібліотек: TLS, HTTP, HTML, CSS, JavaScript, малюнки й розкладка написані для HamixOS.
Перевірені сайти: Wikipedia, DuckDuckGo, Hacker News, GitHub, rust-lang.org, YouTube (без відео), Reddit, BBC, Steam,
The Guardian, fsf.org, MDN.

```sh
nook-browser                               # або меню Nook → Browser
nook-browser https://uk.wikipedia.org/
cargo xtask nook-web https://uk.wikipedia.org/   # той самий браузер у вікні Wayland на Linux
```

| Клавіші | Дія |
|---|---|
| `Ctrl+L` | адреса або пошук |
| `Ctrl+T`, `Ctrl+W` | нова вкладка, закрити вкладку |
| `Alt+←`, `Alt+→` | назад, вперед |
| `Ctrl+R` | оновити |
| `Ctrl+Q` | закрити браузер |

Слова замість адреси шукає DuckDuckGo. Пошук завжди відкриває `html.duckduckgo.com` — версію сайту без скриптів.

## Процеси

| Процес | Що робить | Права після запуску |
|---|---|---|
| `nook-browser` | вікно, вкладки, адреса, історія, малювання готової сцени | звичайна програма Nook |
| `nook-web` (один на вкладку) | HTML, CSS, JavaScript, малюнки, розкладка | `pledge("stdio")`: лише власні канали |
| `nook-fetch` (один на вкладку) | DNS, HTTP, TLS, cookies, кеш | `pledge("stdio inet dns")` |
| `nook-media` (лише Linux) | відео й звук через FFmpeg (LGPL), VA-API або процесор | seccomp і Landlock: без мережі й запису файлів |
| `nook-gpu` (лише Linux) | WebGL через `wgpu` (Vulkan або OpenGL) | seccomp і Landlock: без мережі й запису файлів |

На Linux (`cargo xtask nook-web`) поділ такий самий: вікно запускає себе ще раз у ролі сторінки або мережі, а `nook-confine`
(`userland/web/confine`) обмежує пам'ять процесу, ховає файли через Landlock і дозволяє лише потрібні системні виклики через seccomp.

Рушій не малює, доки попередній кадр не показано: `nook-gpu`, `nook-media` і вікно відповідають `Painted`. Прихована вкладка
отримує `Visible(false)` і зупиняє `requestAnimationFrame` та анімації.

Процес сторінки не має ні файлів, ні мережі, ні екрана. Він просить `nook-fetch` завантажити адресу, а `nook-browser`
віддає сцену (прямокутники, текст, малюнки), яку той перевіряє під час читання.
Повідомлення — кадри з довжиною на початку, не більші за 160 МіБ (`hxweb-wire`).

## Пам'ять і збої

Важка сторінка займає 120–200 МіБ. Коли `hxproc` повідомляє, що вільної пам'яті мало, браузер завершує процес фонової
вкладки, яку найдовше не відкривали. Адреса, історія й місце на сторінці лишаються, і вкладка завантажується знову, щойно
її вибрати.

Якщо процес вкладки впав, браузер сам запускає його знову й повертає сторінку. Після третього збою поспіль лишається
підказка натиснути `Ctrl+R`. Паніка рушія потрапляє в журнал рядком `the page engine failed`.

## Бібліотеки

| Крейт | Шлях | Що в ньому |
|---|---|---|
| `hxtls` | `userland/tls` | TLS 1.3 і 1.2 (X25519, AES-GCM, ChaCha20-Poly1305), X.509, довірені корені |
| `hxinflate` | `userland/inflate` | `gzip`, `deflate`, `zlib` |
| `hxbrotli` | `userland/brotli` | `br` |
| `hxgl` | `userland/web/gl` | WebGL 1 |
| `nook-confine` | `userland/web/confine` | пісочниця процесів браузера на Linux |
| `hximage` | `userland/image` | PNG, JPEG, GIF, WebP |
| `hxfetch` | `userland/web/fetch` | HTTP/1.1, перенаправлення, cookies, кеш, правила походження, черга запитів (`pool.rs`) |
| `hxweb` | `userland/web/engine` | HTML, CSS, розкладка, SVG, форми, прив'язки DOM |
| `hxjs` | `userland/js` | JavaScript: байткод-машина без JIT |
| `nook-scene` | `userland/nook/scene` | сцена і її малювання |

Крейти `hxweb`, `hxjs`, `hxfetch` не містять `unsafe`.

Виняток із правила про залежності, який дозволив власник: `nook-media` використовує FFmpeg, `nook-gpu` — `wgpu`. Обидва —
окремі процеси поза базою системи.

## WebGL

`hxgl` (`userland/web/gl`) реалізує WebGL 1: розбирає GLSL ES 1.00 і веде стан контексту. Далі є два шляхи з однаковим
результатом (це перевіряє тест `nook-gpu`):

- є GPU: шейдери перекладаються на WGSL, а список дій малює `nook-gpu`;
- GPU немає або `nook-gpu` впав: той самий список малює власний растеризатор на процесорі (згладжування 4×). Так працює HamixOS.

Цикл шейдера, що не закінчується, зупиняється. Текстури бувають плоскі й кубічні; джерело — байти, `<img>`,
`canvas` або `ImageBitmap`. Mip-рівні рахує `nook-gpu` з нульового рівня, надіслані сторінкою рівні не беруться; растеризатор
на процесорі їх не використовує. Немає WebGL 2, framebuffer'ів, `readPixels` і текстур із `<video>`.

## Canvas 2D

`easel.rs` малює на процесорі: шляхи, градієнти, візерунки, тіні, режими змішування, текст, малюнки, `ImageData`,
`OffscreenCanvas`. Полотно, на яке потрапив малюнок іншого сайту без дозволу CORS, не віддає пікселі скрипту.

## JavaScript

Підтримано мову рівня ES2020 (класи, генератори, `async`, `Proxy`, `BigInt`, модулі, іменовані групи) і поширені API: події, таймери,
`fetch`, `XMLHttpRequest`, `MutationObserver`, `IntersectionObserver`, `localStorage`, власні елементи, Shadow DOM,
`history`, Web Animations, Worker, `crypto.subtle`, Media Source Extensions, WebGL 1.
Прив'язки: нативна частина — `script/natives.rs` і `script/nodes.rs`, решта — `script/dom.js`.

Стилі перераховуються лише в гілках документа, яких стосується зміна (`css/restyle.rs`). Для правил з `:has`
рушій пам'ятає, які елементи їм відповідали, і перераховує гілку лише тоді, коли відповідь змінилася. Зміна наведення чи
фокуса, від якої залежить `:has`, досі перераховує всю сторінку. Розкладка завжди повна.

Один скрипт або обробник має 6 секунд, після чого його зупинено. Обмежено також глибину викликів, кількість об'єктів,
вузлів і таймерів та кроки регулярних виразів.

## Безпека

- `https` перевіряє ланцюжок, назву сайту й строк дії; обійти помилку сертифіката не можна.
- Сторінка з інтернету не може звертатися до адрес локальної мережі.
- Дані іншого сайту скрипт отримує лише з дозволу `Access-Control-Allow-Origin`.
- Діє `Content-Security-Policy` для скриптів і запитів: `nonce`, хеші, `strict-dynamic`, заборона `eval`.
- Cookies сайту недоступні скриптам; `document.cookie` показує лише те, що записала сама сторінка.
- Довірені корені — `/etc/ssl/cert.pem` (113 коренів Mozilla, `userland/web/roots/cert.pem`).

## Чого ще немає

- Мережа: HTTP/2, `WebSocket`; cookies і `localStorage` зникають із закриттям вкладки.
- Малюнки й медіа: AVIF; у HamixOS ще немає відео й звуку.
- Скрипти: WebAssembly, `indexedDB`.
- Вигляд: кернінг; системні шрифти мають лише латиницю, грецьку й кирилицю.
- Програма: виділення тексту, завантаження файлів, закладки. `history.back()` зі скрипта ходить лише в межах сторінки.
- Процес вкладки не змінюється при переході на інший сайт.

## Перевірка

```sh
cargo test -p hxweb -p hxjs -p hxtls -p hxfetch
cargo xtask system --arch x86_64 --kvm --desktop      # крок browser: сайт на хості, форма, скрипт, 12 вкладок, «назад»
cargo xtask system --arch x86_64 --kvm --browse https://uk.wikipedia.org/
```

`HX_SNAPSHOTS=<каталог>` зберігає знімки екрана. Сторінку на хості малює приклад `snapshot` крейта `hxweb`.
