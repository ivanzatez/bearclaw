"""One project history for native transcripts and saved Bearclaw journals."""

from contextlib import closing
from datetime import datetime
import re


def journal_key(value):
    return hashlib.sha256(value.encode()).hexdigest()


def read_only(path):
    return sqlite3.connect(path.resolve().as_uri() + "?mode=ro", uri=True, timeout=0.2)


def conversations(chat):
    entries = {}
    cwd = str(chat.cwd)

    def native(agent, sid, title, path, stamp):
        if (
            not isinstance(sid, str)
            or not re.fullmatch(r"[a-zA-Z0-9-]{1,128}", sid)
            or not path.is_file()
        ):
            return
        entries[journal_key(sid)] = (
            stamp,
            title or sid,
            {
                "id": sid,
                "agent": agent,
                "path": str(path),
                "cwd": cwd,
            },
        )

    # Claude's typed-prompt index supplies human titles. The project directory
    # also contains conversations created without a history entry.
    home = Path(os.environ.get("CLAUDE_CONFIG_DIR") or Path.home() / ".claude")
    titles = {}
    try:
        with (home / "history.jsonl").open(encoding="utf-8") as history:
            for line in history:
                try:
                    record = json.loads(line)
                    if record.get("project") == cwd and record.get("display"):
                        titles.setdefault(
                            record.get("sessionId"), str(record["display"])[:180]
                        )
                except (ValueError, AttributeError):
                    continue
    except OSError:
        pass
    project = home / "projects" / re.sub(r"[/.:\\]", "-", cwd)
    for path in project.glob("*.jsonl"):
        # Check the transcript directory as the encoded slug can collide.
        try:
            with path.open(encoding="utf-8") as transcript:
                for line in transcript:
                    row = json.loads(line)
                    if not isinstance(row, dict) or not isinstance(row.get("cwd"), str):
                        continue
                    if Path(row["cwd"]).resolve() != chat.cwd or row.get("isSidechain"):
                        break
                    title = titles.get(path.stem)
                    if not title and row.get("type") == "user":
                        title = text_blocks(row.get("message", {}).get("content"))[:180]
                    if title:
                        native("claude", path.stem, title, path, path.stat().st_mtime)
                        break
        except (ValueError, OSError):
            continue

    home = Path(os.environ.get("CODEX_HOME") or Path.home() / ".codex")
    for path in sorted(home.glob("state_*.sqlite"), reverse=True):
        try:
            with closing(read_only(path)) as db:
                for sid, title, filename, stamp in db.execute(
                    "SELECT id,title,rollout_path,updated_at FROM threads "
                    "WHERE cwd=? AND archived=0 AND source IN ('cli','vscode')",
                    (cwd,),
                ):
                    if filename:
                        native("codex", sid, title, Path(filename), stamp)
            break
        except (OSError, sqlite3.Error):
            continue

    # The CLI sessions a shared chat runs its turns in are that chat, not conversations of their own.
    owned = set()
    for path in chat.path.parent.glob("*.sqlite3"):
        if not re.fullmatch(r"[a-f0-9]{64}", path.stem):
            continue
        try:
            with closing(read_only(path)) as db:
                settings = dict(db.execute("SELECT key,value FROM settings"))
                try:
                    current = json.loads(settings.get("native_v1") or "{}").values()
                    owned.update(
                        sid
                        for sid in [
                            *json.loads(settings.get("native_owned") or "[]"),
                            *(r.get("id") for r in current if isinstance(r, dict)),
                        ]
                        if isinstance(sid, str)
                    )
                except (ValueError, TypeError, AttributeError):
                    pass
                if settings.get("cwd") != cwd or "model" not in settings:
                    continue
                first = db.execute(
                    "SELECT substr(text,1,160) FROM messages WHERE role='user' ORDER BY id LIMIT 1"
                ).fetchone()
                agent, _ = json.loads(settings["model"])
            existing = entries.get(path.stem)
            sid = settings.get("source_id") or (existing[2]["id"] if existing else None)
            entries[path.stem] = (
                path.stat().st_mtime,
                (existing[1] if existing and existing[1] != sid else None)
                or (first[0] if first else "New conversation"),
                {
                    "saved": True,
                    "journal": path.stem,
                    "id": sid,
                    "cwd": cwd,
                    "agent": agent,
                },
            )
        except (OSError, sqlite3.Error, ValueError):
            continue

    for sid in owned:
        entry = entries.get(journal_key(sid))
        if entry and not entry[2].get("saved"):
            del entries[journal_key(sid)]

    rows = []
    for key, (stamp, title, source) in sorted(
        entries.items(), key=lambda item: item[1][0], reverse=True
    ):
        when = datetime.fromtimestamp(stamp).strftime("%m-%d %H:%M")
        rows.append((key, f"{when}  {' '.join(title.split())}", source))
    return rows
