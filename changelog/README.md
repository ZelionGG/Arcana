# Release notes

Copy [0.1.0.json](0.1.0.json) to `MAJOR.MINOR.PATCH.json` in this directory.
Use the stable GitHub tag without its leading `v`. Keep all published notes here and drafts elsewhere.
Arcana embeds only the 10 newest releases. The oldest one in the dialog links
to the full release history on GitHub.

- Write the release date in English (`en`) and French (`fr`).
- Give each section a Lucide Slint `IconSet` name such as `Library`, `Gamepad2`,
  `Play` or `Archive`. Use the exact capitalization without the `IconSet.` prefix.
- Supply both translations for each title and bullet. Keep each string on one line.
- Put sections and bullets in display order. Use at least one of each.

Run `cargo test --locked about_opens` to compile the notes and check the dialog.
The build sorts releases by semantic version, newest first. It embeds the notes
and icons in the executable. No changes to Rust, Slint or translation catalogs
are needed for a new release.
