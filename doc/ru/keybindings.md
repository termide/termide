# Клавиатурные сокращения

Termide канонизирует каждое событие клавиатуры перед сравнением с
бин­дом. Канонизация выполняется один раз на диспетчинге, и её
результат вместе с исходным сырым событием передаётся вниз по
конвейеру в виде `KeyChord`. Панели и модальные окна выбирают
нужную форму:

- **`canonical`** — для матчинга хоткеев, интерпретации vim-команд,
  захвата клавиш в Settings.
- **`raw`** — для ввода текста (`InsertChar`), проброса в PTY
  терминальной панели, ввода в поисковой строке.

Текст, набираемый в редакторе или отправляемый программе внутри
терминальной панели, **никогда** не переписывается канонизацией —
кириллица, shifted-знаки, locale-зависимые символы доходят до
адресата без изменений. Единственное исключение — аккорд `Ctrl` с буквой
другой раскладки, отправленный в терминал: у кириллической буквы нет
управляющего кода, поэтому `Ctrl+С` уходит как `Ctrl+C` (`^C`) своей
физической клавиши.

Текстовое поле (ввод в модале, строка поиска, промпт агента) тоже сверяет
свои `Ctrl`-сочетания — выделить всё, копировать, вырезать, вставить,
отменить — по канонической форме, а набираемые в нём буквы остаются
сырыми.

## Что исправляет канонизация

| Особенность | Поведение |
| --- | --- |
| Кириллические буквы на той же физической клавише, что и латиница (`й`/`q`, `ь`/`m`, …) | Маппятся в латиницу — бинд `Alt+M` срабатывает и при QWERTY, и при ЙЦУКЕН. |
| Перевод `REPORT_ALTERNATE_KEYS` shifted-glyph | Crossterm переписывает `Shift+Ctrl+=` → `Char('+') + Ctrl` (Shift сожран, символ заменён). Нормализатор обращает: `Char('+') + Ctrl` → `Char('=') + Ctrl + Shift`. |
| Caps Lock и ложный Shift на буквах | Когда `REPORT_EVENT_TYPES` пометил `KeyEventState::CAPS_LOCK`, флаг Shift на буквах сбрасывается перед сравнением. |
| Коллапс `Ctrl+/` в VTE → `Ctrl+7` | Только если Kitty proto **не** активен: `Ctrl+7` → `Ctrl+/`. |

## Универсальные vs расширенные биндинги

Некоторые хорды не могут быть закодированы любым терминалом. Termide
делит дефолты на два уровня и предупреждает при старте, если активный
терминал не может доставить настроенные хорды расширенного уровня.

### Универсальные (работают на любом VT100+ терминале)

- `Alt+буква`, `Ctrl+буква` (буквы → ASCII control 0x01–0x1A).
- `F1`–`F12` и `F1`–`F12` с **одним** модификатором (`Shift+F*`,
  `Alt+F*`, `Ctrl+F*`).
- Стрелки с **одним** модификатором (`Shift+Up`, `Ctrl+Up`, `Alt+Up`),
  а также с `Ctrl+Shift` (`Ctrl+Shift+Up` приходит как `\e[1;6A`).
- `Home`, `End`, `PgUp`, `PgDn` + один модификатор.
- `Enter`, `Tab`, `Esc`, `Backspace`, `Delete`, `Insert` + один
  модификатор.
- `Alt+цифра`.
- `Alt+пунктуация` (`Alt+/`, `Alt+,`, `Alt+.`, …).

### Расширенные (требуют Kitty keyboard protocol)

- `Ctrl+пунктуация`, с `Shift` или без (`Ctrl+-`, `Ctrl+=`, `Ctrl+,`, `Ctrl+.`,
  `Ctrl+Shift+-`) — кроме
  `Ctrl+/` и `Ctrl+\`, которые доходят до termide и на legacy-терминалах
  (см. примечание под дефолтами ниже).
- `Ctrl+Shift+буква`.
- `Ctrl+Alt+что-либо`.
- `Alt+Shift+буква` и `Alt+Shift+стрелка` — VTE в legacy режиме отдаёт
  `\eL` для `Alt+Shift+l`, неотличимое от `Alt+L`; биндинг
  `Alt+Shift+...` не сможет совпасть.
- Модификаторы `Super` / `Meta` / `Hyper`.

Дефолты расширенного уровня сохраняются как де-факто стандарты
редакторов:

| Бинд | Действие | Секция | Универсальная альтернатива |
|---|---|---|---|
| `Ctrl+Alt+R` | `replace_all` | `editor` | `Alt+R` |
| `Ctrl+.` | `toggle_comment` | `editor` | `Ctrl+/` |
| `Ctrl+Shift+Z` | `redo` | `editor` | `Ctrl+Y` |
| `Ctrl+Shift+S` | `save_as` | `editor` | — |
| `Ctrl+Shift+R` | `reload` | `editor` | — |
| `Ctrl+Shift+F` | `search_content` | `file_manager` | — |
| `Ctrl+Shift+H` | `search_replace` | `file_manager` | — |

Терминал без Kitty proto присылает `Ctrl+Shift+<буква>` как простой
`Ctrl+<буква>`, и клавиша достаётся действию, привязанному к нему:
`Ctrl+Shift+S` сохраняет на месте, `Ctrl+Shift+Z` отменяет,
`Ctrl+Shift+R` заменяет текущее совпадение, пока идёт замена, а
`Ctrl+Shift+F` открывает поиск по имени в файловом менеджере. На таком
терминале termide журналирует на старте предупреждение со списком
затронутых биндов; перепривяжите их через Settings → Keybindings.

## macOS: Option — это не Alt

На macOS все терминалы по умолчанию трактуют `Option` как модификатор
**композиции текста**: Ghostty `macos-option-as-alt=false`, kitty
`macos_option_as_alt no`, iTerm2 Option=Normal, в Terminal.app «Use
Option as Meta key» выключено. Поэтому `Option+F` приходит составным
символом `ƒ` без бита ALT, и все дефолты `Alt+<символ>` недостижимы:
глобальные действия на `Alt+<буква>`, `Alt+1`…`Alt+9` (переход к
проекту), `Alt+\`, `Alt+-` и `Alt+=`, а в редакторе `Alt+,`, `Alt+.` и
`Alt+R`. Клавиши, не производящие текста, это
затрагивает по-разному в разных терминалах: в Ghostty клавиши, не
производящие текста, сохраняют бит ALT, поэтому `Option+F9`,
`Option+Up/Down` и `Option+Backspace` работают, а Terminal.app снимает
модификатор и с них тоже и присылает голый `Up`.

Средство termide — флаг Kitty `REPORT_ALL_KEYS_AS_ESCAPE_CODES`: он
заставляет терминал сообщать `Option+F` как `Alt+F`, даже пока система
продолжает композицию. Флаг выставляется на старте только на macOS и
только на терминалах, объявляющих Kitty keyboard protocol, и
управляется опцией:

```toml
[general]
report_all_keys = true  # по умолчанию
```

Она же — *Option как Alt* в группе «Ввод» на странице «Общие» окна настроек;
изменение вступает в силу при следующем запуске termide.

Цена одна: композиция через dead key и IME больше не доходит до
termide, то есть `Option+E` `E` → `é` внутри приложения перестаёт
работать. Кому нужен составной ввод — ставьте `report_all_keys = false`
и либо перепривязывайте затронутые действия, либо переключайте `Option`
в `Alt` в самом терминале (Ghostty `macos-option-as-alt = true`, в
Terminal.app «Use Option as Meta key»). Флаг также заставляет терминал
сообщать нажатия самих модификаторов — они отбрасываются на границе
событий.

Если бинды `Alt+<клавиша>` не могут срабатывать, termide пишет на
старте предупреждение в Журнал с подходящим для текущего терминала
средством.

### Ghostty переопределяет Option+Left / Option+Right

Независимо от описанной выше композиции Ghostty поставляется со
следующими дефолтами для macOS:

```
keybind = alt+arrow_left=esc:b
keybind = alt+arrow_right=esc:f
```

Это конвенция пословного перемещения из readline, и она срабатывает до
того, как клавиша дойдёт до termide: `Option+Left` приходит двумя
байтами `ESC b`, которые разбираются как `Alt+B`, а `Option+Right` — как
`Alt+F`. Поэтому в Ghostty эти два сочетания не просто не доходят до
`prev_group` / `next_group` — они запускают то, что привязано к `Alt+B`
и `Alt+F`, а это по умолчанию *Добавить закладку* и *Новый файловый
менеджер*.

Средствами termide это не чинится: Ghostty применяет привязку раньше, чем
в дело вступает клавиатурный протокол, поэтому `Option+Left` приходит
двумя байтами `ESC b` и неотличим от настоящего `Alt+B`. Префиксы привязок
Ghostty (`global:`, `all:`, `unconsumed:`, `performable:`) и key tables не
умеют ограничивать привязку одним приложением.

Раньше termide поставлял `Alt+A` / `Alt+D` как альтернативы для этих двух
действий, что обходило проблему без правки Ghostty. Эти буквы отданы
действиям, к которым тянется рука в первую очередь: `Alt+D` отсоединяет,
`Alt+A` открывает панель агента, — поэтому лечить это теперь нужно в
конфиге Ghostty.

Чтобы вернуть себе `Option+Left` / `Option+Right`, снимите привязки в
`~/.config/ghostty/config`:

```
keybind = alt+arrow_left=unbind
keybind = alt+arrow_right=unbind
```

Перечитать конфиг — `Cmd+Shift+,` или перезапуск Ghostty. Учтите, что это
настройка уровня терминала: заодно пропадёт пословное перемещение в шелле.
Оно восстанавливается на стороне шелла — для zsh в `~/.zshrc`:

```zsh
bindkey "^[[1;3D" backward-word   # Option+Left
bindkey "^[[1;3C" forward-word    # Option+Right
```

или для bash в `~/.inputrc`:

```
"\e[1;3D": backward-word
"\e[1;3C": forward-word
```

Это стандартные xterm-последовательности, которые Ghostty шлёт для
`Alt+Left` / `Alt+Right` после снятия собственных привязок; проверить, что
именно отправляет ваш терминал, можно через `cat -v` с последующим
нажатием клавиши.

На `Option+Up` / `Option+Down` такой привязки в Ghostty нет, и они
нормально доходят до `prev_panel` / `next_panel`.

### Alt+Shift+= и Alt+Shift+- не доходят до termide на macOS

`panel_grow_vertical` и `panel_shrink_vertical` — единственная пара
дефолтов, которую macOS оставляет недоступной. Option сворачивает
`Option+Shift+=` в один составной символ — `±` на латинской раскладке, `«`
на русской, — и терминал сообщает этот символ вместо клавиши. Соответствие
зависит от раскладки, поэтому развернуть его обратно, как `+` → `Shift+=`
на других платформах, нельзя.

Меняйте высоту панели мышью либо перепривяжите оба действия через
Настройки → Горячие клавиши на сочетания без `Shift`.

### Terminal.app не может воспользоваться этим средством вовсе

Terminal.app не реализует Kitty keyboard protocol, поэтому включать
`report_all_keys` не на чем, и все привязки `Alt+<буква>` остаются
недоступны, пока не включено **Настройки → Профили → Клавиатура → «Use
Option as Meta key»**. С этой настройкой `Option+F` доходит до termide как
`Alt+F`.

Стрелки и после этого требуют отдельного внимания. В профиле Terminal.app
есть привязки, отправляющие `ESC b` / `ESC f` для `Option+Left` /
`Option+Right` — та же коллизия, что в Ghostty, они приходят как `Alt+B` /
`Alt+F`, — а с `Option+Up` / `Option+Down` модификатор снимается целиком, и
приходят голые `Up` / `Down`. И то и другое правится в списке привязок на
той же вкладке «Клавиатура». Измерено на macOS 26.5:

```
Option+Left   -> Alt+Char('b')      Option+Up   -> Up   (без ALT)
Option+Right  -> Alt+Char('f')      Option+Down -> Down (без ALT)
```

`Option+Up` / `Option+Down` доходят до termide без изменений, как только
включена Option-as-Meta; правки требует только горизонтальная пара — через
unbind в Ghostty, показанный выше.

### macOS: `Option+Z` невозможно назначить

`Alt+<буква>` относится к универсальному уровню и на macOS работает, как
только активен Kitty-протокол, — за одним исключением. `Option+Z` —
единственная комбинация на US-раскладке, дающая **заглавный** глиф: `Ω`
(U+03A9). Терминал считает его символом со сдвигом и сообщает как:

```
Char('Ω') + SHIFT      ← бита ALT нет вовсе
```

тогда как `Option+Q` и `Option+T` корректно приходят как `Char('q') + ALT` и
`Char('t') + ALT`. Канонизация тут бессильна: бит ALT не пришёл, а обратное
отображение `Ω` → `z` ломало бы ввод грекам.

Поэтому привязка `Alt+Z` на macOS не срабатывает никогда. Выбирайте другую
букву — именно по этой причине `detach_instance` по умолчанию назначен на
`Alt+D`.

### macOS резервирует часть функциональных клавиш

`F11` занята в macOS под *Show Desktop* (Mission Control) и до терминала
не доходит, поэтому альтернатива `F11` для *переключения стека* из
коробки не работает — используйте `Alt+Backspace`.

Шире: пока в **Системных настройках → Клавиатура** не включено
«Использовать клавиши F1, F2 и т. д. как стандартные функциональные»,
весь F-ряд шлёт медиаклавиши и ни один бинд `F<n>` недостижим. Для
большинства глобальных действий это стоит лишь F-половины пары: меню
по-прежнему открывается `Alt+M`, когда `F9` не работает. Но перечисленные
ниже дефолты привязаны к функциональной клавише и больше ни к чему,
поэтому до включения настройки они недоступны полностью:

| Действие | Сочетание | Секция |
|---|---|---|
| Развернуть панель в группе | `Alt+F11` | `general` |
| Удалить строку | `F8` | `editor` |
| Найти далее | `F3` | `editor` |
| Найти ранее | `Shift+F3` | `editor` |
| Перейти к определению | `F12` | `editor` |
| Найти использования | `Shift+F12`, `F24` | `editor` |
| Переименовать символ | `F4` | `editor` |
| Поставить или снять точку останова | `Ctrl+F8` | `editor` |
| Начать отладку | `F5` | `editor` |
| Следующее изменение | `F7` | `editor` |
| Предыдущее изменение | `Shift+F7` | `editor` |
| Распаковка архивов | `Alt+F9` | `file_manager` |
| Просмотр файла | `F3` | `git_status` |
| Редактирование файла | `F4` | `git_status` |
| Сброс фильтра | `Shift+F3` | `database` |

Собственные клавиши панели агента `F2`–`F8` фиксированы, и с ними то же
самое; их заменяют другие пути: `/rename` — `F2`, `/usage` — `F3`, `Esc`
в пустом поле ввода — `F4`, `/fork` — `F5`, список сессий на баннере
новой сессии — `F6`, `/new` — `F7` и `/clear` — `F8` (см.
[Агент](agent.md)).

При старте на macOS termide пишет предупреждение с их перечнем. Либо
включите настройку, либо перепривяжите эти действия через
Настройки → Горячие клавиши.

## Совместимость терминалов (2026)

| Терминал | Kitty keyboard protocol |
| --- | --- |
| kitty | полная |
| foot 1.13+ | полная |
| WezTerm | полная |
| Ghostty | полная |
| iTerm2 | полная |
| rio | полная |
| Windows Terminal Preview 1.25+ | полная |
| alacritty | частичная (CSI-u, без enhancement flags) |
| xterm | частичная (требует ручной настройки) |
| GNOME Terminal / Tilix / VTE | нет (в разработке) |
| Konsole | нет (планируется) |
| tmux | проксирует (зависит от хоста) |

Если ваш терминал не объявляет Kitty proto и вы полагаетесь на хорды
расширенного уровня, либо переключитесь на поддерживающий терминал,
либо переопределите задействованные действия на универсальные хорды
в `config.toml` → `[*.keybindings]`.

## Обнаружение конфликтов

Settings → Keybindings показывает inline-предупреждение при
назначении хорда, уже используемого другим действием. Хорд, который
это же действие уже принимает, отклоняется сразу — он лишь добавил бы
в строку второе написание клавиши, на которую действие и так
откликается, — а причина показывается на его месте. Обнаруживаются
три класса конфликтов:

- **В одной секции** — два действия одной секции делят хорд; второе
  становится недостижимым.
- **Cross-section shadow** — глобальный хорд перекрывает панельный;
  панельный никогда не сработает.
- **Cross-section ambient** — пересечение между двумя панелями;
  только активная панель получит событие, обычно безопасно, но
  стоит знать.

Если у хорда несколько владельцев, предупреждение называет самого
важного: сначала действие той же секции, затем глобальное действие,
которое перехватывает хорд раньше любой панели. Горячая клавиша команды
весит столько же, сколько глобальное действие, и называется как
`commands.<имя>`.

Конфликты в одной секции и перекрытия глобальными хордами также
журналируются при старте — конфликт в одной секции даже тогда, когда
хорд назначен и в других секциях.

## Переопределение дефолтов

Любой биндинг можно переопределить в `config.toml`. Строки парсятся в
канонической форме, поэтому `"Alt++"` ≡ `"Alt+Shift+="` и
`"Ctrl+Й"` ≡ `"Ctrl+Q"`:

```toml
[general.keybindings]
panel_grow_vertical = "Alt+Shift+="
panel_shrink_vertical = "Alt+Shift+-"
open_projects = "Alt+\\"

[editor.keybindings]
trigger_completion = ["Ctrl+J", "Ctrl+Space"]
toggle_comment = ["Ctrl+/", "Ctrl+."]
replace_all = ["Ctrl+Alt+R", "Alt+R"]

[file_manager.keybindings]
switch_directory = "Ctrl+\\"

[terminal.keybindings]
switch_directory = "Ctrl+\\"
```

Примечание: `Ctrl+/` и `Ctrl+\` работают даже на legacy-терминалах
(например VTE) через quirks в `KeyNormalizer` — VTE шлёт их как
control-байты `\x1F` и `\x1C`, которые crossterm парсит в `Ctrl+7` /
`Ctrl+4`, а нормализатор переводит обратно в слэш / обратный слэш.

Для любого действия поддерживается несколько альтернатив — перечислите
их в массиве. Окно справки показывает их все, меню — первую.

Три действия настраиваются в одном разделе, а работают и в другом. Журнал
git открывает файл вне termide по `open_external` из
`[file_manager.keybindings]` (по умолчанию `O` и `Alt+Enter`), так что
клавиша, переназначенная или снятая там, меняется в обеих панелях. Редактор
сменяет себя шестнадцатеричным видом своего файла по `toggle_hex` из
`[viewer.keybindings]` (`Ctrl+L`), а переключается между просмотром и
правкой по `toggle_view` из того же раздела (`Ctrl+E`).

То же самое настраивается и без правки файла: в Settings → Keybindings
в каждой строке перечислены все клавиши действия, `Left`/`Right`
перемещают курсор между ними, `Enter` захватывает комбинацию для
клавиши под курсором, а `[+]` в конце фокусной строки дописывает новую
альтернативу. См. [ui.md](ui.md#модал-настроек-settings).

### Действия без привязки

Некоторые действия поставляются без привязки. Для `prev_project` /
`next_project` каждое ещё свободное сочетание где-нибудь конфликтует с
сочетанием рабочего стола или оболочки: `Ctrl+Alt+Left` / `Ctrl+Alt+Right`
переключают рабочие столы в ряде Linux-окружений, а `Alt+.` в bash вставляет
последний аргумент. `goto_panel_1` … `goto_panel_9` отдали `Alt+1` … `Alt+9`
действиям `goto_project_1` … `goto_project_9`, которые переключают на открытый
проект с этим номером. Назначьте их на то, что свободно в вашей системе. У действий редактора и
терминала в таблице клавиши тоже нет; их предлагает меню панели (`Alt+K`) там, где они применимы:

| Действие | Что делает |
|----------|------------|
| `prev_project` / `next_project` | Переключает на предыдущий / следующий открытый проект в том порядке, в каком их перечисляет меню `Проекты` |
| `goto_panel_1` … `goto_panel_9` | Переводит фокус в группу панелей (колонку) с этим номером |
| `fold_all` / `unfold_all` (`[editor.keybindings]`) | Сворачивает / разворачивает все блоки файла |
| `stage_change` / `unstage_change` / `revert_change` (`[editor.keybindings]`) | Индексирует, убирает из индекса или откатывает изменение под курсором или в выделенных строках |
| `send_to_agent` (`[editor.keybindings]`, `[terminal.keybindings]`) | Вставляет выделение (в терминале также последнюю команду или последние строки) в промпт агента |
| `copy_command_output` (`[terminal.keybindings]`) | Копирует вывод последней команды |

```toml
[general.keybindings]
prev_project = "Shift+F5"
next_project = "Shift+F6"
goto_panel_1 = "Shift+F1"
```

Чтобы вернуть цифры панелям, переназначьте в том же файле и проекты.
`goto_panel_N`, назначенный на `Alt+N`, когда `goto_project_N` не задан,
считается копией старого умолчания, сохранённой прежней версией, и уступает
место новому:

```toml
[general.keybindings]
goto_panel_1 = "Alt+1"
goto_project_1 = "Shift+F1"
```

Клавиша `goto_project_N` показывается рядом с проектом в меню `Проекты`.

### Все действия

Все действия каждой секции с клавишами из коробки. Settings → Keybindings показывает те же имена. Клавиша в `config.toml` заменяет весь список своего действия; `[]` оставляет действие без клавиши.

#### `[general.keybindings]`

| Действие | Клавиши по умолчанию |
|---|---|
| `toggle_menu` | `Alt+M`, `F9` |
| `new_file_manager` | `Alt+F` |
| `new_terminal` | `Alt+T` |
| `new_editor` | `Alt+E` |
| `new_journal` | `Alt+L` |
| `open_help` | `Alt+H`, `F1` |
| `open_preferences` | `Alt+P` |
| `open_projects` | `Alt+\` |
| `new_project` | `Alt+N` |
| `open_git_status` | `Alt+G` |
| `open_bookmark_add` | `Alt+B` |
| `open_outline` | `Alt+O` |
| `open_agent` | `Alt+A` |
| `open_diagnostics` | `Alt+I` |
| `open_git_log` | `Alt+C` |
| `close_panel` | `Alt+W`, `Alt+X`, `F10` |
| `toggle_stack` | `Alt+Backspace`, `F11` |
| `swap_left` | `Alt+PageUp` |
| `swap_right` | `Alt+PageDown` |
| `move_first` | `Alt+Home` |
| `move_last` | `Alt+End` |
| `resize_smaller` | `Alt+-` |
| `resize_larger` | `Alt+=` |
| `toggle_fullscreen_panel` | `Alt+F11` |
| `panel_grow_vertical` | `Alt+Shift+=` |
| `panel_shrink_vertical` | `Alt+Shift+-` |
| `panel_action_menu` | `Alt+K`, `Shift+F10` |
| `prev_group` | `Alt+Left` |
| `next_group` | `Alt+Right` |
| `prev_panel` | `Alt+Up` |
| `next_panel` | `Alt+Down` |
| `goto_panel_1` | — (без клавиши) |
| `goto_panel_2` | — (без клавиши) |
| `goto_panel_3` | — (без клавиши) |
| `goto_panel_4` | — (без клавиши) |
| `goto_panel_5` | — (без клавиши) |
| `goto_panel_6` | — (без клавиши) |
| `goto_panel_7` | — (без клавиши) |
| `goto_panel_8` | — (без клавиши) |
| `goto_panel_9` | — (без клавиши) |
| `prev_project` | — (без клавиши) |
| `next_project` | — (без клавиши) |
| `goto_project_1` | `Alt+1` |
| `goto_project_2` | `Alt+2` |
| `goto_project_3` | `Alt+3` |
| `goto_project_4` | `Alt+4` |
| `goto_project_5` | `Alt+5` |
| `goto_project_6` | `Alt+6` |
| `goto_project_7` | `Alt+7` |
| `goto_project_8` | `Alt+8` |
| `goto_project_9` | `Alt+9` |
| `quit` | `Alt+Q` |
| `detach_instance` | `Alt+D` |
| `open_command_palette` | `Ctrl+P` |
| `open_path` | `Ctrl+G` |
| `copy` | `Ctrl+C` |
| `cut` | `Ctrl+X` |
| `paste` | `Ctrl+V` |

#### `[editor.keybindings]`

| Действие | Клавиши по умолчанию |
|---|---|
| `save` | `F2`, `Ctrl+S` |
| `save_as` | `Ctrl+Shift+S` |
| `reload` | `Ctrl+Shift+R` |
| `undo` | `Ctrl+Z` |
| `redo` | `Ctrl+Y`, `Ctrl+Shift+Z` |
| `duplicate_line` | `Ctrl+D` |
| `delete_line` | `F8` |
| `toggle_comment` | `Ctrl+/`, `Ctrl+.` |
| `search` | `Ctrl+F` |
| `search_next` | `F3` |
| `search_prev` | `Shift+F3` |
| `replace` | `Ctrl+H` |
| `replace_current` | `Ctrl+R` |
| `replace_all` | `Ctrl+Alt+R`, `Alt+R` |
| `select_all` | `Ctrl+A` |
| `trigger_completion` | `Ctrl+J`, `Ctrl+Space` |
| `show_hover` | `Ctrl+K` |
| `goto_definition` | `F12` |
| `find_references` | `Shift+F12`, `F24` |
| `rename_symbol` | `F4` |
| `code_action` | `Alt+Enter` |
| `toggle_breakpoint` | `Ctrl+F8` |
| `start_debug` | `F5` |
| `next_change` | `F7` |
| `prev_change` | `Shift+F7` |
| `stage_change` | — (без клавиши) |
| `unstage_change` | — (без клавиши) |
| `revert_change` | — (без клавиши) |
| `send_to_agent` | — (без клавиши) |
| `fold` | `Alt+,` |
| `unfold` | `Alt+.` |
| `fold_all` | — (без клавиши) |
| `unfold_all` | — (без клавиши) |

#### `[file_manager.keybindings]`

| Действие | Клавиши по умолчанию |
|---|---|
| `rename` | `F2`, `R` |
| `view` | `F3`, `V` |
| `edit` | `F4`, `E` |
| `copy` | `F5`, `C` |
| `move_item` | `F6`, `M` |
| `create_dir` | `F7`, `D` |
| `create_file` | `F`, `Ctrl+N`, `Shift+F4` |
| `delete` | `Delete`, `F8` |
| `delete_permanently` | `Shift+Delete`, `Shift+F8` |
| `info` | `F12`, `Space` |
| `pack` | `P`, `Alt+F5` |
| `unpack` | `Alt+F9` |
| `search` | `Ctrl+F`, `Alt+F7` |
| `search_content` | `Ctrl+Shift+F` |
| `search_replace` | `Ctrl+Shift+H` |
| `refresh` | `Ctrl+R` |
| `go_parent` | `Backspace` |
| `go_home` | `~` |
| `switch_directory` | `Ctrl+\`, `Alt+F1` |
| `go_to_path` | `Ctrl+G` |
| `toggle_selection` | `Insert` |
| `select_all` | `Ctrl+A` |
| `select_group` | `+` |
| `unselect_group` | `-` |
| `invert_selection` | `*` |
| `open_external` | `O`, `Alt+Enter` |
| `toggle_hidden` | `.` |

#### `[git_status.keybindings]`

| Действие | Клавиши по умолчанию |
|---|---|
| `stage` | `S` |
| `unstage` | `U` |
| `view` | `F3` |
| `edit` | `F4` |
| `info` | `Space`, `F12` |
| `revert` | `Backspace`, `Delete` |
| `refresh` | `Ctrl+R` |
| `toggle_folds` | `Ctrl+O` |

#### `[git_diff.keybindings]`

| Действие | Клавиши по умолчанию |
|---|---|
| `toggle_collapse` | `Enter` |
| `toggle_folds` | `Ctrl+O` |
| `edit` | `F4`, `E` |
| `refresh` | `F5`, `Ctrl+R` |
| `scroll_half_up` | `Ctrl+U` |
| `scroll_half_down` | `Ctrl+D` |
| `toggle_stage` | `Space` |
| `discard` | `D` |
| `undo_discard` | `U` |
| `select_lines` | `V` |
| `prev_hunk` | `[` |
| `next_hunk` | `]` |
| `keep_all` | `A` |
| `reject_all` | `X` |

#### `[git_log.keybindings]`

| Действие | Клавиши по умолчанию |
|---|---|
| `info` | `Space` |
| `view_diff` | `D` |
| `refresh` | `Ctrl+R` |
| `search` | `Ctrl+F` |

#### `[terminal.keybindings]`

| Действие | Клавиши по умолчанию |
|---|---|
| `scroll_up` | `Shift+PageUp` |
| `scroll_down` | `Shift+PageDown` |
| `scroll_top` | `Shift+Home` |
| `scroll_bottom` | `Shift+End` |
| `search` | `Ctrl+F` |
| `switch_directory` | `Ctrl+\` |
| `send_to_agent` | — (без клавиши) |
| `prev_prompt` | `Ctrl+Shift+Up` |
| `next_prompt` | `Ctrl+Shift+Down` |
| `copy_command_output` | — (без клавиши) |

#### `[database.keybindings]`

| Действие | Клавиши по умолчанию |
|---|---|
| `sort` | `S` |
| `filter` | `Ctrl+F`, `F3` |
| `clear_filter` | `Shift+F3` |
| `detail` | `Space`, `F12` |
| `copy_row` | `Ctrl+Y` |
| `refresh` | `Ctrl+R` |

#### `[viewer.keybindings]`

| Действие | Клавиши по умолчанию |
|---|---|
| `toggle_hex` | `Ctrl+L` |
| `toggle_view` | `Ctrl+E` |
| `open_external` | `O`, `Alt+Enter` |
