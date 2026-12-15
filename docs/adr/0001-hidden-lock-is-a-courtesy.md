# Hidden lock is a courtesy

The Hidden view can ask for a four-digit PIN before it shows. The PIN is stored as an Argon2id hash. Games, artwork, and `library.json` stay in the clear.

A lock that encrypted the library would still leak titles, prefixes, and Steam ids on disk, and it would be slower to reverse than this choice is worth. Forgetting the PIN means editing `settings.json`; there is no back door in the UI.

Wrong tries are written to `settings.json` with the window they belong to, so quitting Arcana does not reset the pause. Clearing those fields is the same class of recovery as removing the PIN.

The five-minute window starts with the first failed attempt. Three failures at 0, 120 and 290 seconds leave ten seconds to wait, including after a restart. Keep this existing rule so saved windows retain the same meaning.
