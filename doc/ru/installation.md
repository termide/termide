# Руководство по установке

Это руководство описывает различные способы установки Termide на вашу систему.

## Быстрая установка (Linux/macOS)

Скрипт определяет систему и предлагает подходящие способы: бинарный файл,
пакет `.deb` или `.rpm`, Homebrew, Nix или Cargo.

```bash
curl -fsSL https://raw.githubusercontent.com/termide/termide/main/install.sh | sh
```

Где glibc системы старше 2.34, он берёт статическую сборку musl; каждую
загрузку сверяет с файлом `.sha256`, опубликованным рядом с ней в релизе, и
ничего не устанавливает, если файла нет или он не совпадает. `sudo` он
вызывает, только когда этого требует каталог установки. Переменные
окружения меняют его поведение:

- `TERMIDE_VERSION` — установить указанную версию вместо последней. Её
  учитывают бинарный файл, пакеты, Nix и Cargo; Homebrew ставит текущую версию
  из tap, что бы в ней ни стояло.
- `TERMIDE_INSTALL_DIR` — установить бинарный файл не в `/usr/local/bin`
  (`$PREFIX/bin` в Termux), а в другое место.

## Скачать готовый бинарный файл (Рекомендуется)

Самый простой способ начать работу — скачать готовый бинарный файл для вашей платформы.

### Шаг 1: Скачивание

Посетите страницу [GitHub Releases](https://github.com/termide/termide/releases) и скачайте последнюю версию для вашей платформы:

**Linux x86_64** (также работает в WSL/WSL2; glibc 2.34 и новее — RHEL 9,
Debian 12, Ubuntu 22.04 и позже; более старым системам — статическая сборка musl):
```bash
wget https://github.com/termide/termide/releases/download/0.55.0/termide-0.55.0-x86_64-unknown-linux-gnu.tar.gz
```

**Linux x86_64 — статический musl** (Alpine, distroless-контейнеры,
любая система без glibc):
```bash
wget https://github.com/termide/termide/releases/download/0.55.0/termide-0.55.0-x86_64-unknown-linux-musl.tar.gz
```

**Linux ARM64** (Raspberry Pi, ARM серверы):
```bash
wget https://github.com/termide/termide/releases/download/0.55.0/termide-0.55.0-aarch64-unknown-linux-gnu.tar.gz
```

**Linux ARM64 — статический musl** (Android/Termux, Alpine ARM, любая ARM64-система без glibc):
```bash
wget https://github.com/termide/termide/releases/download/0.55.0/termide-0.55.0-aarch64-unknown-linux-musl.tar.gz
```

**macOS Intel (x86_64)**:
```bash
curl -LO https://github.com/termide/termide/releases/download/0.55.0/termide-0.55.0-x86_64-apple-darwin.tar.gz
```

**macOS Apple Silicon (M1/M2/M3)**:
```bash
curl -LO https://github.com/termide/termide/releases/download/0.55.0/termide-0.55.0-aarch64-apple-darwin.tar.gz
```

### Шаг 2: Распаковка

```bash
tar xzf termide-*.tar.gz
```

### Шаг 3: Запуск

```bash
./termide
```

### Шаг 4: Установка в систему (Опционально)

Чтобы установить Termide системно, переместите бинарный файл в директорию из PATH:

```bash
# Linux
sudo mv termide /usr/local/bin/

# macOS
sudo mv termide /usr/local/bin/
```

Теперь вы можете запускать `termide` из любого места в терминале.

## Переносимый статический бинарник (Alpine / контейнеры)

С каждым релизом публикуется полностью статическая сборка **musl**: она не
линкует разделяемых библиотек и работает на любом дистрибутиве Linux, включая
Alpine и минимальные контейнеры. SSH и TLS — библиотеки на Rust (rustls + russh +
russh-sftp — без OpenSSL и libssh2), а немногий код на C, например SQLite,
вкомпилирован, поэтому это тот же код, просто собранный
под musl.

```bash
wget https://github.com/termide/termide/releases/download/0.55.0/termide-0.55.0-x86_64-unknown-linux-musl.tar.gz
tar xzf termide-0.55.0-x86_64-unknown-linux-musl.tar.gz
./termide

# Проверка полной статичности — нет разделяемых библиотек
ldd ./termide   # → "not a dynamic executable"
```

Чтобы собрать самостоятельно, flake предоставляет рецепт как деривацию; она
собирается под архитектуру машины, на которой запущена (x86_64 или ARM64):

```bash
nix build github:termide/termide#termide-static
./result/bin/termide
```

Бинарник можно скопировать в контейнер или урезанный образ Alpine — он работает
без установленных `musl-dev` или `glibc`. (Сборка ARM64 musl используется и для
[Android / Termux](#android-termux).)

## Установка через пакетный менеджер

Пакетам, как и gnu-сборке, нужна glibc 2.34 или новее; рядом с каждым в релизе лежит его файл `.sha256`.

### Debian/Ubuntu (.deb)

```bash
wget https://github.com/termide/termide/releases/download/0.55.0/termide_0.55.0-1_amd64.deb
sudo apt install ./termide_0.55.0-1_amd64.deb
```

### Fedora/RHEL/CentOS (.rpm)

```bash
wget https://github.com/termide/termide/releases/download/0.55.0/termide-0.55.0-1.x86_64.rpm
sudo rpm -i termide-0.55.0-1.x86_64.rpm
```

### Arch Linux (AUR)

```bash
# Сборка из исходников
yay -S termide

# Или установка готового бинарника
yay -S termide-bin
```

### Homebrew (macOS/Linux)

```bash
brew tap termide/termide
brew install termide
```

### NixOS/Nix (Flakes)

```bash
# Запуск без установки
nix run github:termide/termide#termide-bin

# Установка в профиль пользователя
nix profile install github:termide/termide#termide-bin

# Или сборка текущей main из исходников (долго)
nix profile install github:termide/termide
```

`termide-bin` — бинарный файл последнего релиза: статический musl в Linux,
обычная сборка в macOS. Компилировать ничего не нужно.

## Сборка из исходников

### Требования

- **Rust**: версия, закреплённая в `rust-toolchain.toml`
- **Git**

### Используя Cargo

```bash
# Клонирование репозитория
git clone https://github.com/termide/termide.git
cd termide

# Сборка в release режиме
cargo build --release

# Бинарный файл будет в target/release/termide
./target/release/termide

# Опционально: Установка в ~/.cargo/bin
cargo install --path .

# Или установка напрямую из репозитория, без клонирования:
CFLAGS=-fno-strict-aliasing cargo install --git https://github.com/termide/termide --locked
```

`CFLAGS` передаёт флаг C, который `.cargo/config.toml` репозитория задаёт для
грамматик подсветки, а cargo при установке из git этот файл не читает; без
него GCC собирает сканеры некоторых грамматик в код, пишущий в освобождённую
память.

> **Примечание:** Termide **не** публикуется на crates.io. `cargo install termide`
> скачает устаревший посторонний ранний релиз — всегда собирайте из исходников
> (клонирование выше) или используйте `cargo install --git …`.

### Используя Nix (с Flakes)

```bash
# Клонирование репозитория
git clone https://github.com/termide/termide.git
cd termide

# Вход в окружение разработки
nix develop

# Сборка с cargo
cargo build --release

# Или сборка напрямую с Nix
nix build
```

## Автодополнение в оболочке

`termide --completions <shell>` печатает скрипт автодополнения для bash, zsh
или fish. После загрузки он дополняет опции `--`, значения `--log-level` и
`--completions`, пути после `--config` и, что полезнее всего на сервере с
несколькими отсоединёнными экземплярами, идентификаторы экземпляров после `--attach`,
получая их из `termide --list-instances` в момент нажатия Tab.

Проще всего поручить размещение файла самому termide:

```bash
termide --install-completions          # для оболочки из $SHELL
termide --install-completions fish     # или назвать её явно
```

bash и fish сами просматривают пользовательский каталог:
`~/.local/share/bash-completion/completions/` (при установленном пакете
`bash-completion`) и `~/.config/fish/completions/`, так что для них на этом
установка заканчивается. У zsh такого каталога нет: скрипт записывается в
`~/.zfunc/_termide`, а termide печатает единственную строку, которую нужно
добавить в `~/.zshrc` до вызова `compinit` или в `~/.zshenv`. Если в этих
файлах `compinit` не вызывается вовсе, termide скажет и об этом: именно он
включает дополнение в zsh, без него не дополняется ни одна команда. Сам
rc-файл termide никогда не правит.

```zsh
fpath=(~/.zfunc $fpath)
```

Скрипт можно и напечатать, чтобы разместить вручную: так удобнее для
репозитория с dotfiles или для bash без пакета `bash-completion`:

```bash
# bash: в ~/.bashrc
eval "$(termide --completions bash)"

# zsh: в каталог из $fpath, затем compinit
termide --completions zsh > ~/.zfunc/_termide

# fish
termide --completions fish > ~/.config/fish/completions/termide.fish
```

Те же три файла лежат в каталоге `completions/` репозитория и в архивах
релизов. Пакеты `.deb`, `.rpm`, AUR и Nix устанавливают их в систему, так что при
установке из пакета в rc-файл оболочки добавлять ничего не нужно.

## Особенности для различных платформ

### Linux

Для готового бинарного файла не требуется дополнительных зависимостей.

При сборке из исходников могут потребоваться пакеты разработки:
```bash
# Debian/Ubuntu
sudo apt-get install build-essential

# Fedora/RHEL
sudo dnf install gcc
```

### macOS

При первом запуске macOS может заблокировать приложение, так как оно не подписано. Чтобы разрешить запуск:
1. Кликните правой кнопкой на `termide` и выберите "Открыть"
2. Нажмите "Открыть" в диалоге безопасности

Альтернативно, удалите атрибут карантина:
```bash
xattr -d com.apple.quarantine termide
```

### Windows (нативный)

Termide работает нативно на Windows 10+ через ConPTY. Для лучшего опыта рекомендуется Windows Terminal.

**WinGet:**

```powershell
winget install Termide.Termide     # установить
winget upgrade Termide.Termide     # обновить
winget uninstall Termide.Termide   # удалить
```

Новый релиз появляется в WinGet не сразу после публикации, а когда его примет Microsoft. Если раньше вы ставили Termide однострочником ниже, сначала [удалите ту копию](#windows-нативный): иначе в PATH окажутся обе.

**Однострочник** (PowerShell 5.1+, права администратора не нужны):

```powershell
irm https://raw.githubusercontent.com/termide/termide/main/install.ps1 | iex
```

Скрипт скачивает последний релиз, устанавливает в `%LOCALAPPDATA%\Programs\termide` и добавляет этот путь в пользовательский PATH. Переменные окружения для настройки:

- `TERMIDE_VERSION` — установить конкретную версию вместо последней.
- `TERMIDE_INSTALL_DIR` — установить в другое место.

На ARM64 Windows 11 устанавливается сборка x64, которая работает через эмуляцию. ARM64 Windows 10 не поддерживается (нет эмуляции x64).

Установщик проверяет скачанный архив по файлу `.sha256`, опубликованному рядом с ним в релизе, и ничего не устанавливает, если этого файла нет или сумма не совпадает.

**Ручная установка:**

1. Скачайте `.zip` архив со страницы [GitHub Releases](https://github.com/termide/termide/releases):
   - `termide-VERSION-x86_64-pc-windows-msvc.zip`
2. Распакуйте архив
3. Запустите `termide.exe` в Windows Terminal

**Пути конфигурации:**
- Конфиг: `%APPDATA%\termide\config.toml`
- Проекты: `%APPDATA%\termide\projects\`
- Логи: `%APPDATA%\termide\projects\<имя>-<хеш>\logs\*.log`

**Удаление:**

Termide, установленный через WinGet, удаляет `winget uninstall Termide.Termide`.
Чтобы удалить установленное однострочником и убрать его из PATH, выполните в PowerShell — с тем же
`TERMIDE_INSTALL_DIR`, что и при установке, если вы его задавали:

```powershell
# Куда он установлен
$dir = if ($env:TERMIDE_INSTALL_DIR) { $env:TERMIDE_INSTALL_DIR } else { "$env:LOCALAPPDATA\Programs\termide" }

# Удалить бинарник, а каталог — если в нём больше ничего нет
Remove-Item -Force "$dir\termide.exe"
if (-not (Get-ChildItem $dir)) { Remove-Item $dir }

# Убрать из пользовательского PATH
$p = [Environment]::GetEnvironmentVariable('Path', 'User') -split ';' |
     Where-Object { $_ -and $_.TrimEnd('\') -ne $dir.TrimEnd('\') }
[Environment]::SetEnvironmentVariable('Path', ($p -join ';'), 'User')
```

Конфигурация и данные проектов хранятся в `%APPDATA%\termide\`. Удалите и
этот каталог, если хотите полное удаление:

```powershell
Remove-Item -Recurse -Force "$env:APPDATA\termide"
```

### Windows (WSL)

Termide также работает в Windows Subsystem for Linux (WSL и WSL2):

1. Установите WSL2, если еще не установлен
2. Скачайте Linux x86_64 бинарный файл внутри WSL:
   ```bash
   wget https://github.com/termide/termide/releases/download/0.55.0/termide-0.55.0-x86_64-unknown-linux-gnu.tar.gz
   tar xzf termide-0.55.0-x86_64-unknown-linux-gnu.tar.gz
   ./termide
   ```

### Android (Termux)

Termide работает в [Termux](https://termux.dev). Используйте **статическую
сборку ARM64 musl** — glibc-сборка `aarch64-unknown-linux-gnu` не запустится на
Android (libc Bionic):

```bash
pkg install git openssh   # инструменты, к которым обращается termide (плюс нужные LSP)
wget https://github.com/termide/termide/releases/download/0.55.0/termide-0.55.0-aarch64-unknown-linux-musl.tar.gz
tar xzf termide-0.55.0-aarch64-unknown-linux-musl.tar.gz
./termide
```

Системный буфер обмена на Android недоступен (нет X11/Wayland), а монитор
ресурсов может показывать неполные данные (ограниченный `/proc`); редактор,
файловый менеджер, git и встроенный терминал работают как обычно.

## Проверка установки

После установки проверьте, что всё работает:

```bash
termide --version
```

## Следующие шаги

- Прочитайте [Руководство по интерфейсу](ui.md) чтобы понять структуру приложения
- Изучите горячие клавиши [Файлового менеджера](file-manager.md)
- Исследуйте возможности [Терминала](terminal.md) и [Редактора](editor.md)
- Настройте внешний вид с помощью [Тем](themes.md)
