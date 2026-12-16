<p align="center">
  <img src="assets/logo.png" width="112" alt="PadPortal logo">
</p>

<h1 align="center">PadPortal</h1>

<p align="center">
  <b>The easiest way to play Minecraft: Bedrock Edition on PC with a PS5 or PS4 controller.</b><br>
  One small app. Click <i>Install driver</i>, click <i>Add</i>, play.
</p>

<p align="center">
  <a href="https://github.com/brontoguana/PadPortal/releases/latest/download/PadPortal.exe"><img src="https://img.shields.io/badge/Download-PadPortal.exe-6d4aff?style=for-the-badge&logo=windows&logoColor=white" alt="Download PadPortal.exe"></a>
</p>

<p align="center">
  <a href="https://github.com/brontoguana/PadPortal/releases/latest"><img src="https://img.shields.io/github/v/release/brontoguana/PadPortal?label=latest" alt="Latest release"></a>
  <img src="https://img.shields.io/badge/Windows-10%20%7C%2011-0078D4" alt="Windows 10 and 11">
  <img src="https://img.shields.io/badge/controllers-DualSense%20%7C%20DualSense%20Edge%20%7C%20DualShock%204-003791" alt="Supported controllers">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-green" alt="MIT license"></a>
  <a href="https://brontoguana.github.io/PadPortal/"><img src="https://img.shields.io/badge/website-PadPortal-9648f0" alt="Website"></a>
</p>

<p align="center">
  <img src="assets/screenshot.png" width="520" alt="PadPortal window showing a connected DualSense Edge and Minecraft ready to add">
</p>

## Quick start

1. **[Download PadPortal.exe](https://github.com/brontoguana/PadPortal/releases/latest/download/PadPortal.exe)** and open it.
2. Click **Install driver** and say **Yes** to the Windows prompt (one time only).
3. Turn on your PS5 or PS4 controller (USB or Bluetooth).
4. Click **Add** next to **Minecraft Launcher**.
5. Play from **Start → Minecraft Launcher (Controller)**. 🎮

When you quit Minecraft, PadPortal turns itself off. Nothing runs in the background, and Steam is never touched.

---

## Why?

Minecraft: Bedrock Edition on Windows only really understands **Xbox** controllers. Plug in a DualSense
and... nothing. The usual fixes are all a bit painful:

| | Works with Bedrock? | Leaves Steam alone? | Setup |
|---|---|---|---|
| Steam "Add a non-Steam game" | No: Steam loses track of Xbox app / Microsoft Store games | Yes | Medium |
| DS4Windows | Yes | No, unless you're careful: it runs all the time and can hide your controller from Steam | Profiles, .NET runtime, drivers, settings |
| **PadPortal** | **Yes** | **Yes: it only runs while the game is open and never hides your controller** | **Two clicks** |

## Step by step

1. **Download `PadPortal.exe`** from the [Releases](https://github.com/brontoguana/PadPortal/releases/latest) page and run it.
   *(Windows may say "Windows protected your PC" because the app is new and unsigned: click **More info → Run anyway**.)*
2. **Install driver**: a one-time install of [ViGEmBus](https://github.com/nefarius/ViGEmBus), the standard free
   driver that lets apps create a virtual Xbox controller. Windows asks for permission once.
3. **Turn on your controller.** PadPortal shows it live, so you can press buttons and see that it works.
4. Click **Add** next to **Minecraft Launcher**.
5. Open **Start → Minecraft Launcher (Controller)** and play. 🎮

That's it. When you close Minecraft, PadPortal switches itself off. Nothing stays running in the background.

## What it does

- **Adds a "(Controller)" version of the game to your Start menu**, using the game's own icon with a small
  controller badge, so it's easy to spot and pin.
- **When you launch it**, PadPortal mirrors each PlayStation controller onto its own virtual Xbox controller,
  starts the game exactly as Windows normally would, and **follows the game**, including the hand-off from the
  Minecraft Launcher to Bedrock itself.
- **When the game closes**, it removes the virtual controller and exits.

Your real controller is opened in *shared* mode and is never hidden, remapped or reconfigured, so
**Steam, Steam Input and every other app keep working exactly as before.**

### Supported controllers

| Controller | USB | Bluetooth |
|---|---|---|
| DualSense (PS5) | ✅ | ✅ |
| DualSense Edge | ✅ | ✅ |
| DualShock 4 (PS4) | ✅ | ✅ |

### Button layout

Buttons map by position, so everything is where your thumbs expect:

| PlayStation | Xbox | | PlayStation | Xbox |
|---|---|---|---|---|
| ✕ Cross | A | | L1 / R1 | LB / RB |
| ○ Circle | B | | L2 / R2 | LT / RT (analog) |
| □ Square | X | | L3 / R3 | Left / right stick click |
| △ Triangle | Y | | Options | Start (Menu) |
| D-pad | D-pad | | Create / touchpad click | Back (View) |
| PS button | Guide | | | |

### Other games

PadPortal works with any game that supports Xbox controllers but not PlayStation ones. Click
**Add another game...** and pick it from your Start menu. Steam games aren't listed, because Steam already
handles PlayStation controllers for those.

## FAQ

**Does it change anything about how Steam sees my controller?**
No. PadPortal never hides your controller and only runs while a "(Controller)" game is open.

**Do I need DS4Windows, .NET, or anything else?**
No. PadPortal is a single `.exe` with no dependencies besides the ViGEmBus driver it installs for you.

**Can I start Bedrock directly instead of the launcher?**
Yes: add **Minecraft for Windows** instead of (or as well as) the Minecraft Launcher.

**What about Minecraft: Java Edition?**
Java Edition has no controller support at all, so a virtual Xbox controller can't help it. Use a controller mod
such as Controlify or MidnightControls instead.

**The game sees no controller / sees two controllers.**
Open PadPortal and check the live controller view. If you also run DS4Windows or similar, close it while you play
through PadPortal. *Open log* at the bottom of the window shows what PadPortal did.

**How do I uninstall?**
In PadPortal, click **Remove** on each game. Then delete `%LOCALAPPDATA%\Programs\PadPortal`,
`%LOCALAPPDATA%\PadPortal` and the *PadPortal* Start menu entry. The driver can be removed from
*Settings → Apps* (*ViGEm Bus Driver*) if nothing else uses it.

## Command line

```
PadPortal.exe                  open the setup window
PadPortal.exe --play <app id>  what the "(Controller)" shortcuts run
PadPortal.exe --wrap <app id>  create a "(Controller)" shortcut without the window
PadPortal.exe --list-apps      list Start menu apps and their ids
PadPortal.exe --probe          print live controller input for 20 seconds
```

## Building from source

Requires Rust (stable, MSVC toolchain) on Windows.

```
cargo build --release
```

The binary is `target/release/padportal.exe`. Tagging a commit `vX.Y.Z` and pushing the tag runs the GitHub
Actions workflow that builds and attaches `PadPortal.exe` to a release.

## Credits

- [ViGEmBus](https://github.com/nefarius/ViGEmBus) by Nefarius Software Solutions: the virtual controller driver
- [vigem-client](https://crates.io/crates/vigem-client), [hidapi](https://crates.io/crates/hidapi),
  [egui](https://github.com/emilk/egui), [tiny-skia](https://github.com/linebender/tiny-skia)

## License

MIT. See [LICENSE](LICENSE).

---

<sub>PadPortal is an independent project and is not affiliated with or endorsed by Mojang, Microsoft or Sony.
Minecraft is a trademark of Mojang Synergies AB. PlayStation, DualSense and DualShock are trademarks of Sony
Interactive Entertainment Inc. Xbox is a trademark of Microsoft Corporation. PadPortal does not include any
of their artwork: game icons are read from games already installed on your PC.</sub>
