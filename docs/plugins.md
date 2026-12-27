# Script plugins

When `http`, `rss` and `push` aren't enough, and you need to combine two
APIs, calculate something or filter a list, write a few lines of
[Rhai](https://rhai.rs/book/), a small scripting language that reads like
JavaScript or Rust. Glance runs the script on a schedule and shows its result.
You don't need Rust and you don't need to rebuild anything; it works the same
in the Android app.

```yaml
- type: script
  id: countdown
  title: Countdown
  every: 1h
  options:
    events:
      Summer holiday: 2027-08-01
      New Year: 2027-01-01
  code: |
    let rows = [];
    for name in options.events.keys() {
        rows.push(#{ title: name, detail: `${days_until(options.events[name])} days` });
    }
    rows
```

Put `countdown` in `layout:` and it shows as a list:

    COUNTDOWN
    New Year            5 days
    Summer holiday    217 days

The **Countdown**, **Bin day** and **Hacker News with points** recipes in
Settings are complete examples.

## How it works

- The **value of the script's last line** becomes the panel's data:
  - a number → shown big (`4213`)
  - text → shown as a line (`"Recycling on Tuesday"`)
  - a list → one row per item. Items can be text, or maps like
    `#{ title: "Milk", detail: "2" }`. A map such as `#{ EUR: 1.19, USD:
    1.28 }` lists as label/value rows.
- `options:` from the config is available as `options`. `${ENV_VAR}` in its
  text values is replaced from the environment, so keys can stay out of the
  config.
- The display settings from [`http`](no-code.md#http-any-json-api) work too:
  `title`, `show`, `value`, `items`, `item_title`, `item_detail`, `prefix`,
  `suffix`, `decimals` and `limit`. So does a custom `templates:` block,
  where `p.raw` is the script's whole result.
- `every:` sets how often it runs (default `15m`, 1 minute minimum). If a run
  fails, the last good result stays on screen and the footer says what went
  wrong.

## Inline code or a file

Short scripts can live in the config as `code: |`. For longer ones, open
**Settings → Plugins**, where you can:

- create and edit `.rhai` files in a `plugins` folder next to your config;
- **Test run** a script and see its result and log before saving (it uses the
  `options` of the integration that uses the file);
- **Save**, which checks the script first, and the dashboard switches to the
  new version straight away.

Then use the file with `file:` instead of `code:`:

```yaml
- type: script
  id: greet
  file: plugins/greet.rhai
  options: { name: Sam }
```

On a server you can also just put `.rhai` files in that folder yourself.

## What scripts can use

| | |
|---|---|
| `options` | The integration's `options:`. |
| `get(url)`, `get(url, headers)` | Fetch a page as text. `headers` is a map, e.g. `#{ Authorization: "Bearer " + options.token }`. |
| `get_json(url)`, `get_json(url, headers)` | Fetch and parse JSON. |
| `post_json(url, body)`, `post_json(url, body, headers)` | POST a map or list as JSON, and parse the JSON answer. |
| `get_feed(url)` | Fetch an RSS/Atom feed as a list of `#{ title, source, link, epoch }`. |
| `parse_json(text)`, `parse_feed(text)` | Parse text you already have. |
| `now()` | `#{ epoch, year, month, day, hour, minute, weekday, date, time }` in your timezone, e.g. `now().weekday == "Friday"`. |
| `days_until(date)` | Whole days until `"2027-08-01"` (0 today, negative once it's passed). |
| `date_epoch(date)` | `"2027-08-01"` or `"2027-08-01T09:30"` as Unix time, in your timezone. |
| `format_number(x)`, `format_number(x, decimals)` | `1234.5` → `"1,234.5"`. |
| `log(text)`, `print(text)` | Write to the log (shown after a test run, and in Settings → Recent log). |
| `throw "message"` | Stop with an error, shown in Settings. |

Plus everything built into Rhai: strings, arrays (`push`, `sort`, `filter`,
`map`, `extract`…), maps, loops, functions, and string interpolation with
backticks: `` `${n} days` ``. See the [Rhai book](https://rhai.rs/book/).

## Safety

Scripts are sandboxed, so a plugin someone shares with you can't harm your
device:

- They **can't** read or write files, run programs, load other scripts
  (`import`), or `eval` code. The only outside access is the HTTP functions
  above.
- Each run is limited to **20 requests**, **20 seconds**, **2 MB** per
  response, and a fixed amount of work and memory. A script stuck in a loop
  is stopped.
- What a script returns is shown as text, never as HTML, unless you write a
  custom template.

They *can* fetch any web address, including ones on your home network (that's
how a Home Assistant script works), and they see whatever you put in
`options`. Read a shared script before using it, as you would a recipe.

## Tips

- Start in **Settings → Plugins** with *Test run*: you see the exact result
  without touching the dashboard.
- `log(x)` anything you're unsure about, such as `log(parse_json(...).keys())`.
- Keep `every:` modest: e-ink isn't for live tickers, and APIs have limits.
- A script that returns nothing (its last line is a statement like
  `let x = 1;`) is an error. End with the value to show.
