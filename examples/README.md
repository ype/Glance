# Recipes

Ready-made additions for Glance. In the app, open **Settings → Recipes** and
tap **Add**; or copy a file's contents into `integrations:` in your config and
add its `id` to `layout:`.

Each file starts with three comment lines: a title, a description, and
`# place: <region>` for where its panel goes. To share one, add a file here,
list it in `src/core/recipes.rs`, and open a pull request. See
[docs/no-code.md](../docs/no-code.md#share-a-recipe).
