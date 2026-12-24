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

## GitHub Releases

The release workflow uses only the English text from this JSON for the GitHub release description.
Edit only the JSON before tagging. For a local preview from the repository root, run
`python3 packaging/release-notes.py 0.2.0 > target/CHANGELOG.md`.
A manual release run also uploads the rendered file as **release-notes**.
Already published release descriptions stay unchanged.

The generator finds the previous stable tag in Git history, counts the notes
and commits, and links to the full comparison. It lists the latest 100 commits
in a collapsible section. Use a full checkout with tags for local previews.
Before tagging, the comparison ends at the checked-out commit.

For a short English introduction, add an optional top-level `github_summary`
string to the JSON. Arcana ignores this field. Without it, the release still
includes the automatic recap and commit history.
