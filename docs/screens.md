# Screens

Glance draws the same page for every screen, styled for the kind of screen
it's on and laid out for its shape.

![The same day on e-ink, colour e-ink, and a colour screen in light and dark](screens.png)

## The three looks

| `screen` | For | What changes |
| --- | --- | --- |
| `eink` (default) | Black-and-white e-ink: Boox, Bigme, Likebook… | Pure black on white, nothing but text and lines. Redraws only when something changes. |
| `color-eink` | Colour e-ink (E Ink Kaleido / Gallery): Boox Note Air C, Tab Ultra C, Go Color, Bigme Color, PocketBook Color… | Text stays black on white because colour e-ink is pale and coarse. Calendar blocks, the "next" marker and the pig get strong colours. |
| `color` | LCD and OLED: tablets, phones, iPads, monitors | Soft white or dark background, calendar colours, coloured weather icons, a pink pig. Optional dark theme. |

## Choosing the look

The easy way is **Settings → Screen**: pick a look and theme, then apply it to
**this device only** (the browser you're using; remembered by that browser)
or to **all screens** (saved in the config).

Behind that, the look is decided in this order:

1. **The screen's address**: `http://dashboard:8080/?screen=color&theme=dark`.
   Use this to give each screen its own look when one server drives several
   (an e-ink tablet in the hall, a monitor in the kitchen).
2. **This device's choice** from Settings → Screen.
3. **The config**, for the whole dashboard:
   ```yaml
   display:
     screen: color        # eink | color-eink | color
     theme: auto          # light | dark | auto
     dark_from: "21:00"   # for theme: auto
     dark_until: "07:00"
   ```
4. **The Android app's guess**, from the device's maker and model. E-ink
   makers (Onyx/Boox, Bigme, Meebook, Boyue/Likebook, PocketBook, iReader,
   Hanvon, Dasung, Supernote, Mobiscribe, and Hisense's A5/A7/A9 e-ink phones) get
   `eink`; their colour models (names with "C", "Color", "Kaleido" or "Gallery")
   get `color-eink`; everything else gets `color`.
5. Otherwise `eink`.

`theme` only applies to `color` screens; e-ink is always light, because dark
pages ghost badly. With `theme: auto` the page switches to dark at
`dark_from` and back at `dark_until`, so a bedside or kitchen screen isn't
a bright rectangle at night.

## Calendar colours

On colour screens each calendar gets a colour: in the day bar, as a stripe on
agenda and tomorrow rows, on all-day chips and next to now/next. Without
a `color:` the feeds take colours from a palette in order. To choose, use
`#rrggbb` or a name: blue, green, purple, orange, teal, red, pink, brown,
yellow, grey or black.

```yaml
- type: calendar
  feeds:
    - name: Work
      url: https://...
      color: purple
    - name: Family
      url: https://...
      color: "#e67e22"
```

On black-and-white e-ink every calendar is black, as before.

## Sizes and orientation

Text is sized from the screen's shorter side, so the page looks the same on a
6" e-reader and a 27" monitor. The layout changes with the shape:

- **Portrait tablets** (most e-ink): agenda on the left, to-dos and tomorrow
  on the right.
- **Landscape** (tablets turned sideways, monitors, TVs, 800×480 Pi screens):
  now/next and the day bar on the left, with the agenda in a full-height
  right column.
- **Phones held upright** (taller than 3:5): larger text, one column, with
  to-dos and tomorrow side by side under the agenda.

## Android tablets and phones

Install the APK (Android 6 or newer); see the README. The app keeps the screen
on, which matters on LCD tablets. On a tablet that's always on, turn the
brightness down and consider `theme: auto`. The app needs a system WebView
based on Chrome 57 or newer and says so if it's older. Update *Android
System WebView* if that happens.

## iPad, iPhone and other browsers

Run Glance as a server (see the README), then on the iPad:

1. Open `http://<server>:8080/?token=<token>&screen=color` in Safari.
2. Share → **Add to Home Screen**. The icon opens Glance fullscreen,
   with the same address, so it keeps its token and look.
3. Settings → Display & Brightness → Auto-Lock: **Never** while it's on
   its stand, or use Guided Access (Settings → Accessibility) to lock it to Glance.

Android browsers (Chrome → *Add to Home screen*) and Fire tablets (Silk) work
the same way.

## Raspberry Pi or any monitor as a kiosk

On Raspberry Pi OS with desktop, run Glance (or point at another server) and start
Chromium fullscreen at login:

```sh
# ~/.config/labwc/autostart  (Raspberry Pi OS Bookworm, Wayland)
chromium-browser --kiosk --noerrdialogs --disable-infobars \
  --check-for-update-interval=31536000 \
  "http://localhost:8080/?screen=color&theme=auto"
```

Newer images name the browser `chromium` rather than `chromium-browser`.
Early Bookworm images using Wayfire take the command in `~/.config/wayfire.ini`
under `[autostart]`. On older X11 images, put the same command in
`~/.config/lxsession/LXDE-pi/autostart` prefixed with `@`. To stop the screen
blanking, turn off *Screen Blanking* in `raspi-config` → Display Options.

## Kindle, Kobo and other old browsers

The page needs CSS grid and custom properties (Chrome 57, Safari 10.1, Firefox
52 or newer). The built-in browsers on Kindle and Kobo e-readers are older
than that, so the page doesn't lay out properly there. Ways to drive those
screens, such as a server-rendered picture of the page for jailbroken Kindles
and ESP32 e-paper panels, are planned but not done yet.

## Writing panels that work everywhere

Use the theme's CSS variables in your panel CSS (custom `css:` in the config,
templates or plugins) and never a fixed colour. That way your panel follows
the screen's look:

| Variable | Use |
| --- | --- |
| `--ink`, `--paper` | text and background |
| `--muted`, `--soft`, `--dim`, `--faint` | secondary text, from darker to lighter |
| `--line`, `--track` | hairlines, light fills |
| `--strong`, `--on-strong` | a highlighted block and the text on it (black/white on e-ink) |
| `--accent` | small markers that may be coloured |
| `--ev` | the current event's calendar colour (calendar templates) |

To style one look only, prefix a rule with the screen and theme attributes on the page root:

```css
html[data-screen="color"] .my-thing { color: #2f7bd8; }
html[data-theme="dark"] .my-thing { opacity: 0.8; }
```
