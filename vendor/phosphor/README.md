# phosphor

[Phosphor](https://phosphoricons.com) icons in Dear ImGui. `phosphor::add_to(atlas, size)`
merges the icon font into the font added before it; then an icon is text, so it goes in
any label: `imgui::button(format("{} Save", phosphor::FLOPPY_DISK).as_str())`.

Each of the 1530 icons is a constant named as egui-phosphor names it (`FOLDER`, `GEAR`,
`PLAY`, `MAGNIFYING_GLASS`, ...), so code written against `egui_phosphor::regular` keeps its
names. `FONT` is the font file's bytes, for other uses.

`assets/Phosphor.ttf` is Phosphor Icons' Regular font (MIT, LICENSE.md), as the egui-phosphor
0.14.0 crate carries it; `src/icons.ebe` is generated from that crate's codepoint table.
Only the Regular weight is here.

```toml
[dependencies]
phosphor = { path = "../../vendor/phosphor" }
```
