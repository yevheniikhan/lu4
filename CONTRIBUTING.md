# Contributing to STRILA

Thank you for helping. STRILA is a small project, so the process is light.

## Reporting a problem

1. In STRILA open **Log** and click **Report for Claude**. The report is saved to `%APPDATA%\STRILA\logs\` and copied to
   the clipboard; keys and tokens are masked.
2. Open an [issue](https://github.com/yevheniikhan/strila/issues) with what you did, what you expected, what happened,
   and the report attached. Check it once more for anything you would rather not share.

## Changing the code

1. Read [docs/architecture.md](docs/architecture.md) and [docs/building.md](docs/building.md).
2. Keep changes focused; one pull request per topic.
3. Run `cargo test` and `cargo build --release` before opening a pull request. CI runs the same on Windows.
4. Every user-visible string goes through `i18n.rs` with both Ukrainian and English text.
5. UI elements use the components in `src/ui/widgets.rs`: square corners, palette colours, drawn icons, no emoji.
6. Update the user guides and `CHANGELOG.md` (section *Unreleased*) when behaviour changes.

## Style

- `rustfmt` defaults with a line width of about 130 characters (as in the existing code).
- Comments in Ukrainian or English are both fine; log messages may be in Ukrainian.
- Never log secrets: register any new secret with `logging::register_secret`.

## Model catalogue

`catalog/models.json` is read by every installed STRILA from the `main` branch (and embedded at build time as a
fallback). To add a model, change a price or retire a model, edit that file, bump `"updated"` (YYYY-MM-DD) and keep
`"schema": 1`. Only data is allowed: model ids (`[A-Za-z0-9._:/-]`), prices in USD per 1M tokens with optional
`"until"` dates, `"retired"` with a `"replacement"`, scenario models and voice names. `cargo test catalog` checks it.
