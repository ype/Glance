# Writing an integration

> **Check first whether you need code at all.** Most APIs, feeds and phone
> automations can be shown with the `http`, `rss` and `push` integrations
> and a few lines of config: see [no-code.md](no-code.md). Logic such as
> combining APIs or calculating fits in a [script plugin](plugins.md).

An integration is **one Rust file and one or more templates**. It answers two
questions:

1. **How do I get my data?** → `fetch`
2. **How does my data look on screen?** → `panels` (+ a template per panel)

The framework handles everything else:

| You don't write | Because the framework… |
|---|---|
| Timers / scheduling | calls `fetch` every `refresh_every()`, and retries sooner after a failure |
| Error handling UI | keeps showing the last good data and adds "*x* offline since 14:02" to the footer |
| Caching | stores whatever `fetch` returned until the next success |
| E-ink redraw logic | hashes all panel data; the screen reloads only when that hash changes or a panel's `changes_at` time passes |
| Layout | the user places your panels with `layout:` in the config |
| Settings UI | your `EXAMPLE` and `DESCRIPTION` appear on the settings page; your config is validated before saving |
| Demo mode | `demo()` data is shown when `demo: true` (and in tests and screenshots) |

```
config.yaml ──► YourConfig ──► new()
                                  │
          every N minutes ──► fetch() ──► Data   (kept; last good wins)
                                  │
            every page render ──► panels(&Data, now) ──► [Panel { name, template, data }]
                                  │
             layout: side: [yourid.panelname] ──► templates/panels/<kind>/<panel>.html
```

## Steps

1. Create `src/integrations/<name>.rs`, implementing `Source` (skeleton below).
2. Create `templates/panels/<name>/<panel>.html`. Optionally add `style.css`.
3. Register it with one line in `src/integrations/mod.rs`:
   ```rust
   pub mod <name>;
   // …
   register::<<name>::YourType>(),
   ```
4. Add it to your config and put its panel(s) in the layout:
   ```yaml
   layout:
     side: [<name>.<panel>, calendar.tomorrow]
   integrations:
     - type: <name>
       some_setting: 42
   ```
5. Run `cargo test`. `tests/render.rs` renders every panel in demo mode, so
   a template typo fails the tests, not the wall display.

[`src/integrations/bluesky.rs`](../src/integrations/bluesky.rs) is a short,
complete, commented example that calls a real API. Copy it, or start from
the skeleton below.

## Skeleton

```rust
//! One-line description. Panel: `main`.

use crate::core::prelude::*;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)] // typos in the config become clear errors
pub struct ExampleConfig {
    pub thing: String,
    #[serde(default = "default_refresh")]
    pub refresh_minutes: u64,
}
fn default_refresh() -> u64 { 15 }

#[derive(Debug, Clone, Serialize)]
pub struct Item {
    pub title: String,
    pub value: f64,
}

pub struct Example {
    cfg: ExampleConfig,
}

impl Source for Example {
    const KIND: &'static str = "example";
    const DESCRIPTION: &'static str = "What it shows. Panel: main.";
    const EXAMPLE: &'static str = "- type: example\n  thing: hello";
    const TEMPLATES: &'static [(&'static str, &'static str)] =
        &[("example/main.html", include_str!("../../templates/panels/example/main.html"))];
    // const CSS: &'static str = include_str!("../../templates/panels/example/style.css");

    type Config = ExampleConfig;
    type Data = Vec<Item>;

    fn new(cfg: ExampleConfig, _core: &Config) -> anyhow::Result<Self> {
        // Validate settings here; errors are shown on the settings page.
        Ok(Self { cfg })
    }

    fn refresh_every(&self) -> Duration {
        Duration::from_secs(self.cfg.refresh_minutes * 60)
    }

    async fn fetch(&self, ctx: &FetchCtx) -> anyhow::Result<Vec<Item>> {
        // ctx.get_json / ctx.get_text strip URLs from errors (they often hold
        // secrets). For headers (API keys), use ctx.http directly.
        #[derive(Deserialize)]
        struct Api { items: Vec<ApiItem> }
        #[derive(Deserialize)]
        struct ApiItem { name: String, amount: f64 }

        let url = format!("https://api.example.com/v1/items?q={}", self.cfg.thing);
        let api: Api = ctx.get_json(&url).await?;
        Ok(api.items.into_iter().map(|i| Item { title: i.name, value: i.amount }).collect())
    }

    fn demo(&self, _now: DateTime<Tz>) -> Option<Vec<Item>> {
        Some(vec![Item { title: "Sample".into(), value: 1.0 }])
    }

    fn panels(&self, items: &Vec<Item>, _ctx: &RenderCtx) -> Vec<Panel> {
        vec![Panel::new("main", "example/main.html", items).grow()]
    }
}
```

`templates/panels/example/main.html` gets the panel's data as `p`:

```html
{%- from "macros.html" import icon %}
<div class="label">Example</div>
{%- for item in p %}
<div class="fit">{{ item.title }} <b class="num">{{ item.value }}</b></div>
{%- endfor %}
<div class="more" data-more="0" style="display:none"></div>
```

## Pushed data instead of fetching

Some sources can't be fetched: Apple Reminders has no API, for example. Then
the data comes to the dashboard instead: something on your network POSTs it
to `/api/push/<id>?token=…`. [`reminders.rs`](../src/integrations/reminders.rs)
works this way, fed by an iOS Shortcut.

```rust
impl Source for Example {
    const PULLS: bool = false;       // don't call fetch() on a schedule
    const ACCEPTS_PUSH: bool = true; // accept POST /api/push/<id>
    // …
    async fn fetch(&self, _ctx: &FetchCtx) -> anyhow::Result<Self::Data> {
        anyhow::bail!("pushed, not fetched")
    }
    fn parse_push(&self, body: &[u8], received: DateTime<Utc>) -> anyhow::Result<Self::Data> {
        // Parse the request body. An error is returned to the sender and the
        // previous data stays on screen.
    }
}
```

The framework handles the rest:

- It checks the token: pushes from other machines always need it.
- It caps request bodies at 256 KB.
- It saves the last accepted body and replays it at startup, so the data
  survives restarts.
- The Settings page shows the full push URL to copy into the sender.
- Until the first push arrives, the footer says the integration is waiting
  for data.

An integration can also both fetch *and* accept pushes: keep `PULLS` true.

## Tapping on the dashboard, and sending things back

Panels can be interactive. Mark an element with `data-action` and
`data-arg`:

```html
<div class="fit" data-action="toggle" data-arg="{{ item.title }}">…</div>
```

A tap POSTs the `data-arg` to `/api/action/<id>/toggle`, which calls your
integration's `action(name, arg)`, and then the page redraws. The tapped
element dims immediately, so the e-ink screen responds before the redraw.

Two more optional hooks go with it:

- **`attach(&mut self, ctx)`** runs once after `new()`, with the instance's
  id. `ctx.file("pending")` gives a path for state that must survive
  restarts.
- **`outbox(&self)`**: text served at `GET /api/push/<id>`, for the sender
  to pick up, such as reminders ticked on the dashboard that the phone
  should complete.

Requests from other machines to actions and the outbox need the token, just
like pushes. [`reminders.rs`](../src/integrations/reminders.rs) uses all of
these together.

## Panel options

`Panel::new(name, template, data)` plus:

- **`.grow()`**: takes the remaining height of its column. Mark rows
  `class="fit"`; rows that don't fit are hidden and counted in the
  panel's `data-more` element ("+3 more"). Rows that also have `fit-low`
  (e.g. finished events) are hidden first and counted in a `data-more-low`
  element ("+2 earlier").
- **`.scroll()`** (with `.grow()`): scroll instead of hiding rows. Put the
  rows in an element with class `scroll-area` so the panel's header stays
  put, and add an element with `data-scroll-hint` for a "↓ 12 more" line
  (e-ink scrollbars are often invisible). The scroll position survives
  redraws, and goes back to the top after 3 minutes untouched.
- **`.attach()`**: sits right under the previous panel without a divider
  (like `weather.tomorrow` under `calendar.tomorrow`). The two move as one
  unit, for example when the side column goes horizontal in landscape.
- **`.changes_at(Some(t))`**: redraw at time `t` even if no data changed
  (e.g. when the current meeting ends).

## Rules for e-ink

- **Keep panel data stable.** Anything that changes every minute ("in 12
  min", "3h ago") must not be in the data, or the screen will flash every
  minute. Put the timestamp in an attribute and let the page render it:
  `<span data-until="{{ epoch }}" data-mode="in">`, or
  `<span data-ago="{{ epoch }}">`. `tests/render.rs` checks that the page
  version doesn't change from one minute to the next.
- **Both orientations.** The page may be portrait or landscape, and a panel
  can end up in a wide or a narrow column. Size things in `rem` (which scales
  with the screen's short edge), and use `@media (orientation: landscape)`
  only for small adjustments.
- **Views.** If your integration has named groups (feeds, lists, accounts),
  let views hide them: skip items where `ctx.is_hidden(name)` is true in
  `panels()`. Users then write `hide: {<your id>: [name]}` in a view.
- **No I/O in `panels`.** It runs on every render. Do the work in `fetch`.
- **Black, white and one or two greys.** Thick lines, and nothing smaller than
  `0.78rem`. Shared classes: `label`, `num`, `muted`, `empty`, `more`, `chip`,
  `clamp2`, `ellipsis`. Icons: `{{ icon("name") }}`; add new ones in
  `templates/macros.html`.
- **Secrets:** let users write `${ENV_VAR}` and run
  `crate::core::config::expand_env` on the value in `new()`. Never log URLs
  or tokens.

## Recipes

These are outlines, not shipped code.

### Stock ticker

For one price, the `http` integration is enough (see the *Stock price*
recipe). A Rust integration makes sense for a multi-symbol ticker strip.

Free keyless quote endpoints are unofficial and rate-limited, so use an API
with a free key, such as Finnhub, Alpha Vantage or Twelve Data.

- Config: `symbols: [AAPL, MSFT]`, `api_key: ${FINNHUB_KEY}`.
- `fetch`: one request per symbol, e.g.
  `ctx.http.get(url).header("X-Finnhub-Token", &self.key)`, collecting
  `{ symbol, price, change_pct }`. Keep `refresh_minutes` at 5 or more, both
  for the API's limits and because e-ink isn't for live tickers.
- `panels`: a `ticker` panel for the `strip` region (a row of cells, like
  `weather.hourly`) and/or a `list` panel for the side column.
- Use `changes_at` to stop redrawing outside market hours.

### Gmail (unread count, important senders)

Gmail needs OAuth, so the integration stores a **refresh token**:

- Config: `client_id`, `client_secret`, `refresh_token` (all `${ENV}`), and
  an optional `query: "is:unread in:inbox -category:promotions"`.
- `fetch`:
  1. POST to `https://oauth2.googleapis.com/token` with
     `grant_type=refresh_token` to get an access token. Cache it in a
     `Mutex` until it expires.
  2. GET `gmail/v1/users/me/messages?q=…&maxResults=5`, then
     `messages/{id}?format=metadata&metadataHeaders=From&metadataHeaders=Subject`.
- Getting the refresh token is a one-time step on a computer. A small
  `glance auth gmail` subcommand could run the loopback OAuth flow
  and print the token to paste into the settings.
- Privacy: subjects end up on a screen in your home. Consider showing only
  the count and senders.

### Others that fit the pattern

Todoist / Things / Linear tasks, public transport departures, bin collection
days. Anything you can fetch every few minutes and describe as a small list
or number. Many of these work with `http` alone; write Rust when you need
logic the config can't express.
