title: Settings
tile: settings
summary: Change the look, the editor, limits, and shortcuts, choose fonts and themes, and turn off what you don't need.

---

To open Settings, press {key:view.settings}, or choose the gear. Changes apply when you save. **Reset this page to defaults** changes only the page you're on.

![The Settings window with its pages on the left](settings.webp "Ten pages, from Appearance to Advanced.")

| Page | What is there |
|---|---|
| **Appearance** | Theme, size of the interface, font sizes, and how tabs behave |
| **Fonts** | Fonts for the interface and the editor, and packs for other scripts |
| **Editor** | Tabs, brackets, [suggestions](completion), [views in your SQL](view-directives), and formatting |
| **Query execution** | Row cap, timeout, `SET` options for new tabs, and [query shortcuts](running#shortcuts-for-procedures) |
| **Results & export** | Layout, dates, how `NULL` looks, and defaults for files |
| **Connections** | Sign-in, reconnecting, semantic models, and [history](history) |
| **Notebooks & Spark** | [Notebooks](notebooks), and [Spark](spark) with its runtime and libraries |
| **Agents** | [Coding agents](agents) and their limits |
| **Keyboard** | A shortcut for every command |
| **Advanced** | Switches for features, updates, the memory budget, the log, and where files are |

## Themes

**Follow system** switches between Cobalt Light and Cobalt Dark with your computer. Or choose one:

<div class="pair" markdown="1">

![Cobalt Light](theme-light.webp "Cobalt Light")

![Cobalt Dark](theme-dark.webp "Cobalt Dark")

![High Contrast Dark](theme-high-contrast-dark.webp "High Contrast Dark")

![Solarized Light](theme-solarized-light.webp "Solarized Light")

![Dracula](theme-dracula.webp "Dracula")

![Nord](theme-nord.webp "Nord")

</div>

There are also High Contrast Light, Solarized Dark, Catppuccin Latte, and Gruvbox Dark.

## Size

Press {key:view.zoom_in} and {key:view.zoom_out} to change the size of everything, and {key:view.zoom_reset} to go back. The editor and the grid have font sizes of their own in **Appearance**.

## Other scripts

Cobalt draws Japanese, Arabic, Hindi, and other scripts with your system's fonts. If the system has none for a script, Cobalt offers to download one. **Settings > Fonts** lists them.

## Turn features off

**Settings > Advanced > Features** has switches for features such as SSH tunnels, dacpacs, and pop-out windows. If you don't use one, turn it off, and its buttons and menu entries go away. Connections that already use it go on working.

![The feature switches in the Advanced settings](settings-advanced.webp "If a feature gets in your way, turn it off and go on working.")

## Memory

**Result memory budget** is how much memory results can use, 1,024 MB unless you change it. Larger results go to disk. If a [local query](local-queries) runs out of memory, raise this. A bacpac connection uses the new amount after you restart Cobalt.

## The file

Settings are in `settings.toml`. **Settings > Advanced** shows the folder. You can edit the file while Cobalt is closed, or copy it to another computer.
