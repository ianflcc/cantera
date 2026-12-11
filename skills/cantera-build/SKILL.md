---
name: cantera-build
description: Build Minecraft structures (houses, castles, villages, cities, terrain) as .litematic or .schem files with the cantera Python library. Use when the user asks to build, generate or design something in Minecraft, or to fix a cantera build that has floating blocks, broken doors or unsupported torches.
---

# Building with cantera

cantera is a Python library backed by Rust: describe a structure with whole-shape
calls, look at it, check it, save it.

1. Run `python -c "import cantera; print(cantera.guide())"` once and read it. It
   has the rules, the block-state conventions and the API cheat sheet. If the
   import fails: `pip install cantera-mc numpy`.
2. Write the build as a script that ends with `w.save("name.litematic")`.
   Use `w.box`, `sphere`, `cylinder`, `polygon`, `fill`, `replace`, never a Python
   loop over single blocks. Reuse parts with `Template` and `paste_many`.
3. **Look**: `w.render("iso.png")` and `w.render("top.png", view="top", grid=True)`.
   Open the images and compare them with what was asked. Say what is off before
   changing anything.
4. **Check**: `print(w.check())`. Every issue has coordinates and says what is
   wrong. Fix the cause in the script (a missing support block, the other half of
   a door, a gap in the wall), re-run, and check again until `w.check().ok`.
5. `print(w.describe())` is a text view for reasoning when you cannot see a render.
6. Report: the file path, the size (`w.save` returns blocks and region), the
   render, and that `check()` is clean.

Do not claim a build is done while `check()` reports problems or before you have
looked at a render. `w.fingerprint()` tells you whether an edit changed anything.

Without a shell, `python -m cantera.mcp` is a stdio MCP server with the same
loop as tools: `build`, `render`, `check`, `describe`, `save`, `guide`.
