# TinySay

Минималистичный оффлайн-диктовщик для **Windows** на Rust + [Slint](https://slint.dev) — без Tauri, без WebView, без Node.js, без оверхеда GPU-драйверов и без облака.

> **Платформы:** сейчас поддерживается только **Windows**. Поддержка **Linux** и **macOS** планируется (весь системный код уже изолирован в `src/platform/`).

[English version](README.md)

<p align="center">
  <img src="assets/screenshots/main_window_ru.png" alt="TinySay — главное окно" width="480">
</p>

## Возможности

- **Минимальное потребление ресурсов в простое:** ~**57 МБ** Private RAM в трее (`--autostart`) / ~**59 МБ** с открытым окном, **0 МБ GPU**, **0% CPU**. Рендеринг идёт через Slint `renderer-software` + кастомный Win32 `UpdateLayeredWindow` (`ULW_ALPHA`) — без `wgpu`/DX12/OpenGL, с чистой прозрачностью скруглённых углов.
- **Оффлайн-распознавание речи** на базе [`tinyasr 0.1.0`](https://crates.io/crates/tinyasr) (каталог из 38 языковых паков; базовый `en-ru-uk` ~38 МБ в сжатом виде).
- **Прямое скачивание моделей** с перебором публичных зеркал, поддержкой редиректов `308`, прогресс-баром, атомарной распаковкой `.gz` через `.part`, проверкой целостности и ручным импортом файлов.
- **Ленивое автоопределение языка (`TinyLID`)** с защитой от тишины (буферизует ~1.2 с реальной речи по Silero VAD, таймаут до 6 с, фоллбэк на язык интерфейса при тишине, при уверенности < 0.72 передаёт топ-2 языка в `Session::new`). Веса `TinyLID` (~33.7 МБ в RAM) загружаются только на время `Auto`-детекции и сразу освобождаются.
- **Глобальные хоткеи с подавлением** (режимы **«Нажатие» / «Удержание»**, в EN — `Toggle` / `Hold`; физические коды клавиш независимы от раскладки RU/EN: `CapsLock`, `AltRight`, `ControlRight`, `F8` и комбинации) через `WH_KEYBOARD_LL` (клавиша не уходит в систему, `CapsLock` не переключается, инжектированный ввод игнорируется).
- **Переключаемый прозрачный оверлей** поверх окон снизу по центру без перехвата фокуса и кликов:
  - **Капелька**: компактная пульсирующая капля по RMS микрофона, янтарная анимация при обработке, зелёная/красная вспышка.
  - **Полоса**: капсула со статусом, мини-волнами громкости, живым текстом и бейджем языка.

| Капелька (`64×64`) | Полоса (`432×48`) |
| :---: | :---: |
| <img src="assets/screenshots/overlay_droplet_ru.png" alt="Оверлей Капелька" width="380"> | <img src="assets/screenshots/overlay_bar_ru.png" alt="Оверлей Полоса" width="410"> |

<sub>Превью оверлеев отрендерены точно по геометрии и палитре <code>ui/overlay.slint</code>.</sub>

- **Автовставка (`Ctrl+V`)** с возвратом прежнего буфера обмена через ~220 мс и опциональные **автоабзацы (`TinyPar`)**.
- **Нативный трей** («Открыть», «Диктовать» / «Остановить», «Выход»), автозагрузка (`--autostart` через реестр), интерфейс **RU | EN** и поддержка Per-Monitor DPI.

## Ресурсы в простое

Замеры на одной машине (Windows 11 build 26300, 8 ядер, 15.75 GB RAM) — нативный release-билд Rust + software Slint против Electron-клиента в простое:

<p align="center">
  <img src="assets/screenshots/compare_ru.png" alt="TinySay v0.1.0 vs Wispr Flow 1.6.1959" width="760">
</p>

## Установка (Windows)

Скачайте последний релиз в [GitHub Releases](https://github.com/q0wqex/TinySay/releases):

- **Установщик (рекомендуется):** `tinysay-setup-windows-x86_64.exe` — ставит для текущего пользователя в `%LOCALAPPDATA%\Programs\TinySay` (без прав админа), создаёт ярлык в меню «Пуск», опционально добавляет ярлык на рабочий стол и автозапуск, и нормально удаляется через **Параметры → Приложения** (снимает ключ автозапуска и спрашивает, удалять ли модели и настройки).
- **Portable:** `tinysay-portable-windows-x86_64.exe` — автономный `.exe`, который хранит модели (`data\models`) и настройки (`data\config.json`) прямо рядом с собой. Portable-режим также можно включить для переименованного `tinysay.exe`, положив рядом пустой файл `portable` или `portable.txt`.

В обычном (установленном) режиме скачанные модели хранятся в `%LOCALAPPDATA%\tinysay\TinySay\data\models`, настройки — в `%APPDATA%\tinysay\TinySay\config\config.json`.

### Удаление (portable)

Закройте TinySay через трей, выключите автозапуск (если включали) и просто удалите portable `.exe` вместе с папкой `data` рядом с ним.

## Сборка (Windows)

```powershell
cargo test
cargo build --release
```

Сборка установщика локально (нужен [Inno Setup 6](https://jrsoftware.org/isinfo.php)):

```powershell
& "C:\Program Files (x86)\Inno Setup 6\ISCC.exe" "installer\tinysay.iss"
```

Готовые сборки Windows (установщик `tinysay-setup-windows-x86_64.exe` и portable `tinysay-portable-windows-x86_64.exe`) автоматически собираются и публикуются через GitHub Actions при пуше тега `v*`.

## Архитектура

- `ui/` — декларативный интерфейс на Slint (`app.slint`, `main.slint`, `overlay.slint`, `theme.slint`).
- `src/` — платформонезависимое ядро: контроллер (`app.rs`), движок ASR (`engine.rs`), загрузчик (`models.rs`), аудио (`audio.rs`), хоткеи (`hotkey.rs`), конфиг (`config.rs`), локализация (`i18n.rs`).
- `src/platform/windows/` — изолированная Win32-обвязка (`slint_host.rs`, `tray.rs`, `hotkey_hook.rs`, `autostart.rs`, `dialog.rs`) за общим интерфейсом `src/platform/mod.rs` под будущие порты на Linux и macOS.

## Лицензия

**GPL-3.0-or-later** (см. [LICENSE](LICENSE)).
