"""Offer one genuine Windows test notification when explicitly requested."""

import argparse
from contextlib import closing
import os
from pathlib import Path
import sqlite3
import time

from gateway_e2e import GatewayE2E


class NotificationSmoke(GatewayE2E):
    def launch_config(self):
        raise AssertionError("Interactive notification smoke must not launch agents")


def run(gateway):
    test = NotificationSmoke()
    test.gateway = gateway
    test.notifications = "on"
    test.setUp()
    try:
        test.start_gateway()
        session = test.bind()
        test.ok(test.report(session, "question", questionId="native-notification-smoke", kind="coordination",
                            summary="请确认这条本机 Windows 验收通知是否出现在屏幕上。"))

        def offer_status():
            with closing(sqlite3.connect(test.db_path)) as db:
                row = db.execute(
                    "SELECT status FROM question_notifications WHERE question_id='native-notification-smoke'"
                ).fetchone()
            return row[0] if row and row[0] in ("submitted", "unavailable") else None

        status = test.wait_for("a single Windows shell offer", offer_status)
        assert status == "submitted", f"Windows shell offer was {status}"
        print("Windows Shell accepted one test notification. Display is set by Windows.", flush=True)
        time.sleep(8)
    finally:
        test.doCleanups()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("gateway", type=Path)
    parser.add_argument("--send-interactive", action="store_true")
    args = parser.parse_args()
    if os.name != "nt" or not args.send_interactive:
        parser.error("This sends one notification on Windows. Explicitly select --send-interactive.")
    run(args.gateway.resolve(strict=True))
