"""Does BookOrbit's web reader open at a position SyncMark pushed?

Pushes a percentage-only kosync update (what SyncMark sends) for the test book, then opens the
book in BookOrbit's web reader with Playwright and reports which chapter is on screen. The test
EPUB has 30 equal chapters, so 70 % should land around chapter 21.

Usage (after `e2e/bookorbit.sh up` and `source e2e/.state/env`, inside `nix develop .#e2e`):
    python3 e2e/web/reader_position.py [PERCENT] [SCREENSHOT_DIR]
"""

import hashlib
import json
import os
import re
import sys
import urllib.request

from playwright.sync_api import sync_playwright

URL = os.environ["BOOKORBIT_URL"]
PERCENT = float(sys.argv[1]) if len(sys.argv) > 1 else 70.0
OUT = sys.argv[2] if len(sys.argv) > 2 else "."
CHAPTERS = 30


def push_progress(fraction: float) -> None:
    key = hashlib.md5(os.environ["KOSYNC_PASSWORD"].encode()).hexdigest()
    body = json.dumps(
        {"document": os.environ["BOOK_HASH"], "percentage": fraction, "device": "SyncMark", "device_id": "syncmark-e2e-web"}
    ).encode()
    req = urllib.request.Request(
        f"{URL}/api/v1/koreader/syncs/progress",
        data=body,
        method="PUT",
        headers={
            "content-type": "application/json",
            "accept": "application/vnd.koreader.v1+json",
            "x-auth-user": os.environ["KOSYNC_USER"],
            "x-auth-key": key,
        },
    )
    with urllib.request.urlopen(req) as r:
        print("kosync PUT:", r.status, r.read().decode())


def visible_chapters(page) -> list[int]:
    """Chapter numbers whose text is currently laid out in the reader viewport."""
    found = set()
    for frame in page.frames:
        try:
            for el in frame.locator("h1, p").all():
                box = el.bounding_box()
                if not box or box["width"] == 0:
                    continue
                m = re.match(r"Chapter (\d+)", el.inner_text())
                if m and 0 <= box["x"] < page.viewport_size["width"] and 0 <= box["y"] < page.viewport_size["height"]:
                    found.add(int(m.group(1)))
        except Exception:
            continue
    return sorted(found)


def main() -> int:
    push_progress(PERCENT / 100)
    expected = int(PERCENT / 100 * CHAPTERS) + 1

    with sync_playwright() as p:
        browser = p.chromium.launch()
        page = browser.new_page(viewport={"width": 1280, "height": 900})
        page.goto(f"{URL}/login", wait_until="networkidle")
        page.locator("input[type=text]").fill(os.environ["BOOKORBIT_ADMIN_USER"])
        page.locator("input[type=password]").fill(os.environ["BOOKORBIT_ADMIN_PASSWORD"])
        page.get_by_role("button", name="Sign in").click()
        page.wait_for_url(lambda u: "/login" not in u, timeout=15000)

        page.goto(f"{URL}/read/1/1", wait_until="networkidle")
        page.wait_for_timeout(8000)
        shot = os.path.join(OUT, "reader-position.png")
        page.screenshot(path=shot)
        chapters = visible_chapters(page)
        text = page.locator("body").inner_text()
        pct = re.findall(r"\d+\s?%", text)
        browser.close()

    print(f"pushed {PERCENT:.1f}% -> expected chapter ~{expected}; reader shows chapters {chapters}; percentages on screen {pct[:5]}")
    print("screenshot:", shot)
    if not chapters:
        print("FAIL: no chapter text found in the reader")
        return 1
    if min(abs(c - expected) for c in chapters) <= 2:
        print("PASS: the web reader opened at the pushed position")
        return 0
    print("FAIL: the web reader did not open at the pushed position")
    return 1


if __name__ == "__main__":
    sys.exit(main())
