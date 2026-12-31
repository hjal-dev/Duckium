# Duckium

An in-game browser written in Rust and powered by [Servo](https://github.com/servo/servo) that brings [Expansion Store](https://github.com/hjal-dev/ExpansionStore) into Tarkov.

## Table of Contents

- [Features](#features)
- [Installation](#installation)
- [Quick start](#quick-start)
- [What Duckium can do](#what-duckium-can-do)
  - [DuckiumPage](#duckiumpage)
  - [From your mod to the page](#from-your-mod-to-the-page)
  - [From the page to your mod](#from-the-page-to-your-mod)
  - [When it doesn't work](#when-it-doesnt-work)
- [Safety](#safety)
- [Limits](#limits)
- [Build this repository](#build-this-repository)
- [Licence](#licence)

## Features

- Ships as one BepInEx plugin and its engine files
- Runs inside the game and draws a new frame for every game frame
- Shares the rendered page with Unity through DirectX 11, and falls back to ANGLE where that isn't supported, for example on Proton
- Mouse, keyboard, scrolling, clipboard, and messages from the page to your mod

## Installation

Unzip `Duckium-<version>.zip` into your SPT folder. Keep these four DLLs together:

- `BepInEx/plugins/Duckium/Duckium.Unity.dll`
- `BepInEx/plugins/Duckium/Duckium.dll`
- `BepInEx/plugins/Duckium/libEGL.dll`
- `BepInEx/plugins/Duckium/libGLESv2.dll`

## Quick start

Reference `Duckium.Unity.dll` and add the dependency:

```csharp
[BepInDependency("com.hj.duckium", "1.0.0")]
```

Then put a page on a full-screen `RawImage`:

```csharp
DuckiumPage page = image.gameObject.AddComponent<DuckiumPage>();
page.View = image;
page.Loaded = OnLoaded;
page.Message = OnMessage;

if (!page.Begin("https://127.0.0.1:6969/my-page", Screen.width, Screen.height))
{
    Logger.LogWarning(page.FailReason);
}
```

Destroy the object to close the page.

## What Duckium can do

### DuckiumPage

| Member | What it does |
|---|---|
| `DuckiumPage.IsInstalled` | `true` if `Duckium.dll` is there |
| `DuckiumPage.IsInUse` | `true` while any mod has a page open |
| `Begin(url, width, height)` | Opens the page. `false` if it couldn't, see `FailReason` |
| `Loaded` | Called once the page has loaded, and again if Duckium has to reload it with ANGLE |
| `Message` | Called with a name and an optional text when the page sends something |
| `RunScript(text)` | Runs JavaScript in the page |
| `Scale` | Makes the page bigger without losing sharpness. Set it before `Begin`, `1` by default |
| `AcceptInput` | Set it to `false` while your page is hidden, for example behind a loading screen. The mouse and keyboard don't reach the page then. `true` by default |
| `SmoothScrolling` | Glides the mouse wheel. On by default |
| `Failed`, `FailReason` | Check `Failed` while the page is open, and show something else if it turns `true` |

Set `View`, `Scale`, `SmoothScrolling`, `Loaded` and `Message` before `Begin`.

### From your mod to the page

```csharp
page.RunScript("document.title = 'Hello'");
```

### From the page to your mod

```js
window.duckium.send('Buy', '5');
```

`page.Message` is then called with `"Buy"` and `"5"`.

### When it doesn't work

`Begin` returns `false` on startup failure. Check `Failed` after opening and show `FailReason` if it stops. For bug reports, include `BepInEx/LogOutput.log`.

If the graphics driver can't share pages with the game, Duckium logs a warning, reloads the page with ANGLE and keeps using it until the game is restarted. This uses more CPU. To test ANGLE yourself, set the environment variable `DUCKIUM_FORCE_ANGLE` to `1` before you start the game.

## Safety

**Only open pages you trust.** Duckium accepts every HTTPS certificate, because SPT servers make their own. Don't use it for logins or pages from the internet.

## Limits

- One page at a time, and it always fills the screen.
- Servo doesn't support everything Chromium does. There is no video, and some CSS is missing (`mask-image` and
  `text-overflow: ellipsis`, for example). Test your page in the game. Its user agent contains `Servo/`.
- The engine stays loaded after the page closes, so the next page opens quickly.

## Build this repository

Run these commands from the Duckium repo root. The engine needs Rust and LLVM (`LIBCLANG_PATH`).

```powershell
cargo build --manifest-path Engine/Cargo.toml --release --lib
```

The plugin needs the .NET SDK and your game's DLLs in one folder:

```powershell
dotnet build Unity -c Release -p:GameReferences="E:\path\to\References"
```

`Build-Release.ps1 -Engine <path to duckium.dll>` makes the zip and names the file `Duckium.dll`. It takes the two ANGLE DLLs from
the same Cargo build, or from `-AngleDirectory`.

## Licence

Mozilla Public License 2.0, see [LICENSE](LICENSE). Servo is used unchanged. Every library inside `Duckium.dll`, with its
licence, is in [THIRD-PARTY-LICENSES.txt](THIRD-PARTY-LICENSES.txt).
