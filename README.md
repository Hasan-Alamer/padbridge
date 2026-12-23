# Padbridge

Use your PlayStation or Switch controller on Windows as an Xbox 360 or PS4 controller. Small, clean and simple.

### [⬇ Download for Windows](https://github.com/Hasan-Alamer/padbridge/releases/latest/download/padbridge-ui.exe)

![Two controllers with live buttons and battery, and eight controllers at once](docs/home.png)

## Why Padbridge

- **Fixes stick drift.** Turn the sticks once and it corrects them.
- **Fixes L2 and R2 that press by themselves.** Choose where they start.
- **Up to 8 controllers**, each with its battery, also next to the clock.
- **No double presses.** It hides the real controller from games, with HidHide.
- **One 6 MB file**, written in Rust. No .NET, and nothing else to download.

![Stick drift, L2 and R2, buttons and the 3D motion test](docs/features.png)

## What I added

- More from every button: press it twice, hold it, or press two together.
- Buttons are pictures, and light up when you press them.
- A 3D controller that moves like your hand, to test the motion.
- Motion for emulators such as Cemu, Dolphin and Yuzu.
- Arabic, besides English.

What people liked in DS4Windows is here too, only simpler: the touchpad as a mouse, macros, aiming by tilting, light colours, and modes that switch with the game.

## Controllers

| Controller | Works with |
|---|---|
| PS4 | Cable and Bluetooth |
| PS5 | Cable and Bluetooth * |
| Switch Pro | Cable and Bluetooth * |
| PS3 | With the [DsHidMini](https://github.com/nefarius/DsHidMini) driver * |
| Razer, Nacon, Hori and others | Cable * |

\* Not tried with a real one yet. If you have one, [tell me how it goes](https://github.com/Hasan-Alamer/padbridge/issues).

### More than 4 controllers

Windows only knows four Xbox controllers. So games see 1 to 4 as Xbox and 5 to 8 as PS4, and **a game that only supports Xbox sees just the first four**. To choose which four, open a controller's settings, **Games & more**, and change its number.

## Start

1. Download it, open it and press **Install**. It gets the two free drivers it needs by itself, [ViGEmBus](https://github.com/nefarius/ViGEmBus) and [HidHide](https://github.com/nefarius/HidHide).
2. Restart the computer once if it says so.
3. Connect your controller.

Windows may warn you the first time, because the file is not signed: **More info**, then **Run anyway**.

If something stops working later, press **Reinstall** at the bottom of the first page.

## With Steam

Steam can read the controller too, and then every press may come twice. To avoid that:

- Open Padbridge **before** Steam. The easiest way is to turn on **Start with Windows**.
- Keep **Games see it as** on **Xbox**, not PS4.
- Still twice? Close Steam completely, reconnect the controller, and open Steam again.

## Build it yourself

```powershell
cargo build --release
```

## Special thanks

To **[Jays2Kings](https://github.com/Jays2Kings)**, the maker of [DS4Windows](https://github.com/Jays2Kings/DS4Windows). Padbridge is new code, but its ideas began there. Thank you!

Thanks also to the DS4Windows forks for their list of controllers, and to [Nefarius](https://github.com/nefarius) for ViGEmBus and HidHide.
