"""Render the in-app changelog as the GitHub release body."""
import html
import json
import os
import re
import subprocess
import sys
from pathlib import Path

ICONS = {
    "Library": "📚",
    "Play": "▶️",
    "Image": "🖼️",
    "Gamepad2": "🎮",
    "Info": "ℹ️",
    "Archive": "📦",
}


ROOT = Path(__file__).resolve().parents[1]
REPO = "https://github.com/" + os.environ.get("GITHUB_REPOSITORY", "ZelionGG/Arcana")


def git(*args):
    return subprocess.check_output(["git", *args], cwd=ROOT, text=True).strip()


def history(version):
    tag = f"v{version}"
    # A rehearsal runs before the tag exists. Pin its links to the tested commit.
    tagged = git("tag", "--list", tag) and os.environ.get("GITHUB_EVENT_NAME") != "workflow_dispatch"
    tip = tag if tagged else git("rev-parse", "HEAD")
    stable = tag.partition("-")[0]
    tags = git("tag", "--merged", tip, "--sort=-version:refname").splitlines()

    def numbers(value):
        return tuple(map(int, value[1:].split(".")))

    previous = next(
        (t for t in tags if re.fullmatch(r"v[0-9]+[.][0-9]+[.][0-9]+", t)
         and numbers(t) < numbers(stable)),
        None,
    )
    commits = git("log", "--format=%H %s", f"{previous}..{tip}" if previous else tip).splitlines()
    url = f"{REPO}/compare/{previous}...{tip}" if previous else f"{REPO}/commits/{tip}"
    return previous, url, commits


def render(version):
    stable, _, preview = version.partition("-")
    path = ROOT / "changelog" / f"{stable}.json"
    release = json.loads(path.read_text(encoding="utf-8"))
    date = "Preview" if preview else release["date"]["en"]
    previous, url, commits = history(version)
    changes = sum(len(section["notes"]) for section in release["sections"])
    count = len(commits)
    heading = f"Changes since {previous}" if previous else "Initial release"
    lines = [
        f"# Arcana {version} · {date}",
        "",
        f"[Full Changelog]({url}) · [Previous Releases]({REPO}/releases)",
        "",
        f"> **{heading}** · {changes} change{'s' if changes != 1 else ''} · {count} commit{'s' if count != 1 else ''}",
    ]
    if release.get("github_summary"):
        lines.extend([">", f"> {release['github_summary']}"])
    for section in release["sections"]:
        icon = ICONS.get(section["icon"], "✨")
        lines.extend(["", f"## {icon} {section['title']['en']}", ""])
        lines.extend(f"- {note['en']}" for note in section["notes"])
    lines.extend(["", "---", "", "<details>", "<summary>Commit history</summary>", ""])
    for commit in commits[:100]:
        sha, _, subject = commit.partition(" ")
        lines.append(f"- [`{sha[:7]}`]({REPO}/commit/{sha}) <code>{html.escape(subject)}</code>")
    if len(commits) > 100:
        lines.extend(["", f"[View all {len(commits)} commits]({url})"])
    lines.extend(["", "</details>"])
    return "\n".join(lines)


if __name__ == "__main__":
    print(render(sys.argv[1]))
