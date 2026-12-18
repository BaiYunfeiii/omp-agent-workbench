#!/usr/bin/env python3
r"""Offline, read-only diagnosis of OMP Workbench journal_changed (V21).

    python -B check_omp_session.py
    python -B check_omp_session.py --session 1234abcd
    python -B check_omp_session.py --diagnostic <diagnosticId>
    python -B check_omp_session.py --db "C:\path\workbench.sqlite" --id-only

No external packages, OMP launch, network requests, clipboard access or output files.
The default report contains only fixed labels, booleans and counts. Never print raw
exceptions. A Session ID is only emitted when explicitly requested with --id-only.
"""
import sys

sys.dont_write_bytecode = True

import argparse
from collections import Counter, deque
from contextlib import closing
import hashlib
import json
import os
from pathlib import Path
import re
import sqlite3
import stat


class CheckError(Exception):
    """Messages here are fixed, without paths or data from the journal."""


def require(ok, reason):
    if not ok:
        raise CheckError(reason)


def local_file(path):
    # Workbench stores ordinary local files. Never open a URL, device or custom URI.
    require(path and not str(path).startswith(("\\\\", "//")), "请使用本机文件。")
    path = Path(path).absolute()
    require(not str(path).startswith(("\\\\", "//")), "请使用本机文件。")
    require(not path.is_symlink() and path.is_file(), "文件不存在，或不是普通本机文件。")
    return path


def default_db():
    configured = os.environ.get("OMP_WORKBENCH_DB")
    if configured:
        return configured
    local = os.environ.get("LOCALAPPDATA")
    require(local, "无法确定默认工作库，请用 --db 指定 workbench.sqlite。")
    return Path(local) / "OMP-Agent-Workbench" / "workbench.sqlite"


def db_target(path, diagnostic, session):
    require(not str(path).startswith(("\\\\", "//")), "请使用本机工作库。")
    require(Path(path).is_file(), "找不到工作库，请使用 --db 指定实际的 workbench.sqlite。")
    db = local_file(path)
    wal = Path(str(db) + "-wal")
    shm = Path(str(db) + "-shm")
    journal = Path(str(db) + "-journal")
    require(not journal.exists() or not journal.stat().st_size, "工作库有回滚日志，请等工作台保存完成。")
    # A cold database needs no sidecar files. For a live WAL, let SQLite take
    # its normal reader lock and include uncheckpointed commits in the snapshot.
    live = wal.is_file() and wal.stat().st_size > 0
    if live:
        require(shm.is_file() and shm.stat().st_size > 0, "工作库的 WAL 缺少共享索引，请在工作台正常运行时重试。")
    uri = db.as_uri() + "?mode=ro" + ("" if live else "&immutable=1")
    before = db.stat()
    with closing(sqlite3.connect(uri, uri=True, timeout=3)) as conn:
        conn.row_factory = sqlite3.Row
        conn.execute("PRAGMA query_only=ON")
        conn.execute("PRAGMA trusted_schema=OFF")
        conn.execute("PRAGMA temp_store=MEMORY")
        conn.execute("BEGIN")
        error = None
        failed_at = None
        if not session:
            sql = """SELECT ticket_id, ticket_revision, report FROM run_diagnostics
                     WHERE diagnostic_id LIKE ? AND instr(report,'journal_changed')>0
                     ORDER BY seq DESC"""
            for row in conn.execute(sql, ((diagnostic or "") + "%",)):
                doc = json.loads(row["report"])
                if (doc.get("open") or {}).get("code") != "journal_changed":
                    continue
                require(error is None, "诊断编号不唯一，请填写完整编号。")
                error = row
                failed_at = doc.get("timeMs")
                if not diagnostic:
                    break
            require(error is not None, "未找到该报错。可用 --session 加卡片上会话 ID 的末 8 位。")
        sql = """
            SELECT s.id, s.file, t.revision, t.state, t.finished_at,
                   w.journal_digest AS worker_hash, p.digest AS park_hash,
                   p.id AS park, r.state AS run_state,
                   (SELECT session_id FROM deliveries WHERE ticket=t.id ORDER BY id DESC LIMIT 1) AS delivered,
                   r.rowid=(SELECT max(rowid) FROM runs WHERE ticket_id=t.id AND role='worker') AS latest
            FROM sessions s JOIN tickets t ON t.id=s.ticket_id
            JOIN runs r ON r.token=s.run AND r.ticket_id=t.id
            JOIN worker_info w ON w.run=r.token
            LEFT JOIN session_parks p ON p.run=r.token AND p.ticket_id=t.id
                 AND p.session_id=s.id AND p.status='saved'
            WHERE r.role='worker' AND w.source='boardWorker' AND """
        if session:
            rows = list(conn.execute(sql + "s.id LIKE ?", ("%" + session,)))
        else:
            rows = list(conn.execute(sql + "t.id=?", (error["ticket_id"],)))
            if rows:
                require(
                    rows[0]["revision"] == error["ticket_revision"],
                    "报错后工单已变化，不能直接认定是同一轮。请用 --session 指定会话 ID 末 8 位。",
                )
            # The error log is ticket-scoped. Mirror the actual reopen candidate
            # instead of assuming the last visible session must be the right one.
            rows = [
                r
                for r in rows
                if (r["finished_at"] is not None and r["latest"])
                or (
                    r["finished_at"] is None
                    and (
                        (r["state"] == "parked" and r["park"])
                        or (r["state"] == "delivered" and r["delivered"] == r["id"])
                    )
                )
            ]
        require(len(rows) == 1, "没有唯一匹配的看板主会话，请核对工作库，或用 --session 指定完整会话 ID。")
        result = dict(rows[0])
    if not live:
        after = db.stat()
        require(
            (before.st_mtime_ns, before.st_size, before.st_ino)
            == (after.st_mtime_ns, after.st_size, after.st_ino)
            and not (wal.exists() and wal.stat().st_size),
            "读取时工作库已变化，请重新运行。",
        )
    return result, failed_at


def parse(line):
    try:
        data = json.loads(line)
        return data if isinstance(data, dict) else {}
    except (ValueError, UnicodeError, RecursionError):
        return {}


def label(entry):
    # Never print a string from a session. Even custom type names may be private.
    kind = entry.get("type")
    if kind == "message":
        role = entry.get("message") or {}
        role = role.get("role") if isinstance(role, dict) else None
        return "message." + role if role in ("user", "assistant", "toolResult") else "message.other"
    custom = entry.get("customType")
    if custom == "session_exit":
        data = entry.get("data")
        if not isinstance(data, dict) or data.get("kind") != "normal":
            return "exit.other"
        return "exit.pending" if data.get("pendingToolCalls") else "exit.normal"
    if custom in ("omp-workbench-claim", "omp-workbench-saved", "tool_execution_start"):
        return custom
    if kind in (
        "title",
        "title_change",
        "session",
        "session_info",
        "label",
        "model_change",
        "thinking_level_change",
        "compaction",
        "branch_summary",
        "custom",
        "custom_message",
    ):
        return kind
    return "other"


def records(stream):
    stream.seek(0)
    while True:
        raw = stream.readline(32 * 1024 * 1024 + 1)
        if not raw:
            break
        require(len(raw) <= 32 * 1024 * 1024, "存在超过 32 MiB 的单行记录，已停止检查。")
        require(stream.tell() <= 512 * 1024 * 1024, "会话超过 512 MiB，已停止检查。")
        yield raw


def title_slot(title, source, stamp):
    # OMP 19.2.1 reserves a fixed 256-byte mutable first line. A title update
    # may also append a title_change record. Try only values present in this file.
    if not isinstance(title, str) or not isinstance(stamp, str) or len(stamp) > 60:
        return None
    title = title[:256]
    while True:
        slot = dict(type="title", v=1, title=title)
        if source in ("auto", "user"):
            slot["source"] = source
        slot.update(updatedAt=stamp, pad="")
        line = (json.dumps(slot, ensure_ascii=False, separators=(",", ":")) + "\n").encode()
        if len(line) <= 256:
            return line[:-3] + b" " * (256 - len(line)) + line[-3:]
        if not title:
            return None
        title = title[:-1]


def stable(stat_result):
    return (stat_result.st_dev, stat_result.st_ino, stat_result.st_size, stat_result.st_mtime_ns)


def inspect(row, failed_at, id_only=False):
    sid = row["id"]
    require(isinstance(sid, str) and re.fullmatch(r"[a-fA-F0-9-]{8,64}", sid), "会话 ID 格式异常，已停止。")
    require(
        row["file"] and Path(row["file"]).is_absolute() and Path(row["file"]).suffix.lower() == ".jsonl",
        "找不到这段会话的本机 JSONL 文件记录。",
    )
    path = local_file(row["file"])
    with path.open("rb") as f:
        old = os.fstat(f.fileno())
        require(stat.S_ISREG(old.st_mode) and old.st_size <= 512 * 1024 * 1024, "不是普通文件或文件超过 512 MiB。")
        first = f.readline(262144)
        slot = parse(first).get("type") == "title"
        header = parse(f.readline(262144) if slot else first)
        require(
            header.get("type") == "session" and header.get("id") == sid,
            "文件头与工作台登记的会话身份不一致或无法识别。请保留现场，暂勿继续执行。",
        )
        if id_only:
            return sid
        require(row["run_state"] == "done", "当前会话还在运行或未确认退出，暂不比较。")
        expected = row["park_hash"] if row["park_hash"] is not None else row["worker_hash"]
        require(isinstance(expected, str) and re.fullmatch("[a-f0-9]{64}", expected), "该会话没有可用的退出校验值。")
        tail = deque(maxlen=6)
        titles = deque(maxlen=3)
        titles.append((header.get("title", ""), header.get("titleSource"), header.get("timestamp")))
        # Exactly matching a previous digest proves the old bytes were present.
        # A failed match cannot identify the original bytes, nor their writer.
        h, lf, crlf = hashlib.sha256(), hashlib.sha256(), hashlib.sha256()
        offset = None
        for raw in records(f):
            body = raw.rstrip(b"\r\n")
            eol = raw[len(body) :]
            h.update(body)
            if h.hexdigest() == expected:
                offset = f.tell() - len(eol)
            h.update(eol)
            if h.hexdigest() == expected:
                offset = f.tell()
            lf.update(body)
            crlf.update(body)
            if eol:
                lf.update(b"\n")
                crlf.update(b"\r\n")
            if not body.strip():
                continue
            obj = parse(body)
            tail.append(label(obj))
            if obj.get("type") == "title_change":
                titles.append((obj.get("title"), obj.get("source"), obj.get("timestamp")))
        actual = h.hexdigest()
        if actual == expected:
            finding = "match_now"
        elif offset is not None:
            finding = "appended"
        elif expected in (lf.hexdigest(), crlf.hexdigest()):
            finding = "line_endings"
        else:
            finding = "not_reconstructed"
            if slot:
                # Check previous known title slots, alone and with an appended tail.
                for values in reversed(titles):
                    candidate = title_slot(*values)
                    if not candidate or candidate == first:
                        continue
                    variant = hashlib.sha256(candidate)
                    for number, raw in enumerate(records(f)):
                        if number == 0:
                            continue
                        variant.update(raw)
                        if variant.hexdigest() == expected:
                            offset = f.tell()
                            finding = "title_slot" if offset == old.st_size else "title_slot_and_append"
                            break
                    if offset is not None:
                        break
        extra = Counter()
        if offset is not None and offset < old.st_size:
            f.seek(offset)
            while True:
                line = f.readline(32 * 1024 * 1024 + 1)
                if not line:
                    break
                require(len(line) <= 32 * 1024 * 1024 and f.tell() <= 512 * 1024 * 1024, "读取中会话大小超限。")
                extra[label(parse(line)) if line.strip() else "blank"] += 1
            if finding == "appended" and set(extra) == {"blank"}:
                finding = "trailing_whitespace"
        require(
            stable(old) == stable(os.fstat(f.fileno())) == stable(path.stat()),
            "读取过程中会话文件发生变化，请等文件稳定后再试。",
        )
    out = {
        "result": finding,
        "basis": "saved_question" if row["park_hash"] is not None else "worker_exit",
        "headerIdMatch": True,
        "tail": list(tail),
    }
    if offset is not None and offset < old.st_size:
        out.update(appendedBytes=old.st_size - offset, added=dict(extra))
    if row["park_hash"] and row["worker_hash"]:
        out["workerHashMatchesNow"] = row["worker_hash"] == actual
    if isinstance(failed_at, int):
        out["modifiedAfterError"] = old.st_mtime_ns // 1000000 > failed_at
    return out


def main():
    ap = argparse.ArgumentParser(description="只读核对工作台会话文件。默认定位最近的 journal_changed。")
    ap.add_argument("--db", help="自定义工作库完整路径")
    which = ap.add_mutually_exclusive_group()
    which.add_argument("--diagnostic", help="指定诊断编号，至少前 8 位")
    which.add_argument("--session", help="指定会话 ID 末 8 位或完整 ID")
    ap.add_argument("--id-only", action="store_true", help="单独显示完整会话 ID，请勿将它贴回")
    args = ap.parse_args()
    for value in (args.session, args.diagnostic):
        if value is not None:
            require(re.fullmatch(r"[0-9a-fA-F-]{8,64}", value), "请输入 ID 的实际字符，不要含省略号。")
    row, when = db_target(args.db or default_db(), args.diagnostic, args.session)
    result = inspect(row, when, args.id_only)
    if args.id_only:
        print(result)
        return
    descriptions = {
        "match_now": "目前与记录相符。可能已换轮次或文件再次变化。",
        "appended": "找到了与原校验值完全一致的文件前段，后面新增了记录。",
        "trailing_whitespace": "原文件只追加了空白字符。",
        "line_endings": "仅通过还原换行符就匹配了原校验值。",
        "title_slot": "仅还原 OMP 标题栏就匹配了原校验值。",
        "title_slot_and_append": "还原标题栏并排除尾部新增记录后匹配了原校验值。",
        "not_reconstructed": "已确认不一致，无法从现有记录还原变化范围。不能据此判断会话损坏。",
    }
    print(descriptions[result["result"]])
    print("请只分享下面这一行")
    print(json.dumps(result, separators=(",", ":")))


if __name__ == "__main__":
    try:
        main()
    except CheckError as error:
        print("检查停止。" + str(error), file=sys.stderr)
        sys.exit(2)
    except sqlite3.Error:
        print("无法只读查询工作库。请检查版本、工作库路径和文件占用。", file=sys.stderr)
        sys.exit(2)
    except (OSError, ValueError, TypeError, AttributeError, OverflowError, RecursionError):
        print("无法安全读取文件或识别记录。请核对工作库和本机文件。", file=sys.stderr)
        sys.exit(2)
