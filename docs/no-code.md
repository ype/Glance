# Adding things without code

Most "I wish Glance showed…" ideas need no Rust and no rebuild. You add a
few lines to the config on the Settings page and press Save. That works the
same in the Android app on the tablet.

- **Recipes:** the quickest start. Settings → *Recipes* → **Add**. Each one is
  a ready-made snippet from [`examples/recipes/`](../examples/recipes).
- **`http`:** show a number, a line of text or a list from any JSON API.
- **`rss`:** headlines from any RSS or Atom feed.
- **`push`:** show whatever your phone, Home Assistant or a script sends.
- **`script`:** a few lines of sandboxed script when you need logic; see
  [plugins.md](plugins.md).
- **Custom looks:** restyle any panel with your own template and CSS.

Place what you add in `layout:` by its `id`, for example `side: [tasks.list,
bitcoin]`. A bare id means the integration's main panel; `<id>.<panel>` still
works.

## `http`: any JSON API

```yaml
- type: http
  id: bitcoin
  url: https://api.coingecko.com/api/v3/simple/price?ids=bitcoin&vs_currencies=usd
  every: 15m                 # how often to fetch (30s minimum; default 15m)
  title: Bitcoin
  value: bitcoin.usd         # where the value is in the answer
  prefix: "$"
```

The API above answers `{"bitcoin": {"usd": 87412.6}}`, so `value:
bitcoin.usd` picks out the price and the panel shows **$87,413**.

| Setting | Meaning |
|---|---|
| `url` | The address to fetch. `${ENV_VAR}` is replaced from the environment, so keys can stay out of the file. |
| `headers` | Extra request headers, e.g. `Authorization: Bearer ${HA_TOKEN}`. |
| `every` | `30s`, `15m`, `1h`, `1h30m`… |
| `title` | The small heading above the panel. |
| `show` | `number`, `text` or `list`. Leave it out and Glance picks from the data. |
| `value` | Path to the number or text to show. |
| `items` | Path to a list to show. A JSON object works too: one row per key, like exchange rates. |
| `item_title`, `item_detail` | Paths *inside each list item* for its title and the figure on the right. Without `item_title`, Glance uses the item's `title`, `name` or `text`. |
| `prefix`, `suffix` | Text around a number or text value (and around numbers in object lists): `"$"`, `" °C"`. |
| `decimals` | Decimal places for numbers. By default whole numbers stay whole and others get 2. |
| `limit` | Most list rows to show (default 8). The rest show as "+N more". |

If the answer isn't JSON (some endpoints return plain text), it's shown as
text.

### Paths

A path is the way to a value through the JSON, separated by dots:

| JSON | Path | Gives |
|---|---|---|
| `{"data": {"price": 42}}` | `data.price` | `42` |
| `{"items": [{"name": "a"}, {"name": "b"}]}` | `items[1].name` (or `items.1.name`) | `"b"` |
| `[{"q": "Be kind"}]` | `[0].q` | `"Be kind"` |
| anything | `$` or leave it out | the whole answer |

To work out a path, open the API's URL in a browser (Firefox shows JSON
nicely), or look at the panel's `raw` data at `/api/view` (see below).

If a path doesn't match, the Settings page's Status table says so, for
example ``nothing at `data.prise` in the data``, and the panel keeps showing
the last good value.

## `rss`: news, blogs, podcasts, YouTube

```yaml
- type: rss
  id: news
  title: News
  feeds:
    - https://feeds.bbci.co.uk/news/rss.xml
    - https://www.theverge.com/rss/index.xml
  limit: 6
```

Several feeds are merged, newest first, each headline with its source and age.
Works with RSS 2.0, RSS 1.0 and Atom, which covers most sites, podcasts,
YouTube channels (`https://www.youtube.com/feeds/videos.xml?channel_id=…`) and
GitHub releases (`https://github.com/<owner>/<repo>/releases.atom`). Settings:
`feeds` (or one `feed`), `title`, `limit`, `every` (default 30m, 5m minimum)
and `show_source` (default: on when merging feeds). Panel: `headlines`.

## `push`: data sent from elsewhere

```yaml
- type: push
  id: steps
  title: Steps today
  show: number
  stale_after: 6h      # optional: footer warning if nothing new arrives
```

The Settings page shows a **push URL** for it, like
`http://192.168.1.23:8080/api/push/steps?token=…`. POST to it from:

- **an iPhone:** a Shortcut with *Get Contents of URL* (Method: POST, Request
  Body: File, then pick your value). Run it from an automation, e.g. every
  hour or when you leave work.
- **Home Assistant:** a [RESTful command](https://www.home-assistant.io/integrations/rest_command/)
  called from an automation.
- **a script:** `curl --data "Bins out tonight" "http://…/api/push/note?token=…"`

Plain text shows as text (with `show: list`, one row per line). JSON uses the
same `value`, `items` and other settings as `http`. The last push is kept
across restarts. Pushes need the `token:` from your config and `listen:
0.0.0.0:8080` so other devices can reach the tablet.

## Custom looks: templates and CSS

Any integration, including the built-in ones like `calendar`, can replace a
panel's look with its own template, and add CSS:

```yaml
- type: http
  id: quote
  url: https://zenquotes.io/api/today
  value: "[0].q"
  templates:
    main: |
      <div class="label">Quote of the day</div>
      <div class="dp-text">“{{ p.value }}”</div>
      {% if p.raw[0] %}<div class="muted">— {{ p.raw[0].a }}</div>{% endif %}
  css: |
    .dp-text { font-style: italic; }
```

And for the whole page:

```yaml
css: |
  body { font-family: Georgia, serif; }
```

- `templates:` maps a **panel name** (`main`, `headlines`, `agenda`,
  `list`…) to a template. Templates use [Jinja](https://docs.rs/minijinja/latest/minijinja/syntax/index.html)
  syntax: `{{ value }}`, `{% if %}`, `{% for %}`, and filters like
  `|upper`, `|round(1)`, `|default("–")`, `|join(", ")`.
- **`p` is the panel's data.** To see exactly what's in it, open **`/api/view`**
  on the dashboard (there's a link on the Settings page): each panel's
  `data` is `p`.
  - For `http` and `push` panels: `p.title`, `p.kind` (`number`, `text` or
    `list`), `p.value` (formatted), `p.items` (each with `title` and
    `detail`), `p.more` and `p.raw` (the whole API answer).
  - For `rss`: `p.title`, `p.items` (each with `title`, `source`, `link` and
    `epoch`) and `p.more`.
- Guard anything that might be missing with `{% if … %}`: while Glance shows
  demo data, or before the first fetch, `p.raw` won't have the API's shape.
- Values are **HTML-escaped**, so data from an API can't break the page or
  run scripts. Templates are checked when you save, so a typo is reported
  straight away instead of showing a broken panel.
- Handy classes from the built-in styles: `label` (small heading), `muted`
  (grey), `num` (even-width digits), `fit` (shrink text to fit one line),
  `clamp2` (at most two lines), `dp-number`, `dp-text`, `dp-list`.
- Handy attributes, updated in the browser without a reload:
  `<span data-ago="{{ i.epoch }}"></span>` shows "12m" and
  `<span data-until="{{ epoch }}"></span>` counts down.
- E-ink has no colour and redraws slowly: stick to black, white and greys,
  use big type, and avoid anything that animates.

## Share a recipe

A recipe is a YAML file in [`examples/recipes/`](../examples/recipes) with
three comment lines at the top:

```yaml
# Dad joke
# A random dad joke from icanhazdadjoke.com, every three hours. No key needed.
# place: side
- type: http
  id: joke
  url: https://icanhazdadjoke.com/
  every: 3h
  title: Joke
  value: joke
```

The first line is the title, the second says what it shows and what to
change (mention any API key it needs), and the third is the layout area for
its panel: `header`, `hero`, `timeline`, `main`, `side` or `strip`. Add the
file name to the list in [`src/core/recipes.rs`](../src/core/recipes.rs) and
open a pull request. A test checks that every recipe is listed and valid.

## When you need logic

- **A few lines of script** handle combining APIs, calculations and
  filtering, and you can write them on the tablet: see [plugins.md](plugins.md).
- **A Rust integration** is for OAuth (like Gmail), state between fetches,
  or tap actions: see [integrations.md](integrations.md).
