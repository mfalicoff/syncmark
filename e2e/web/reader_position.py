"""Does BookOrbit's web reader open at a position SyncMark pushed?

Optionally pushes a percentage-only kosync update (what SyncMark sends), then opens the book in
BookOrbit's web reader with Playwright and reports which chapter is on screen.

Usage (after `e2e/bookorbit.sh up` and `source e2e/.state/env`, inside `nix develop .#e2e`):
    python3 e2e/web/reader_position.py --push 70 --expect-chapter 22        # 30-chapter test book
    python3 e2e/web/reader_position.py --book LOPSIDED --expect-chapter 20  # position already pushed
"""

import argparse
import hashlib
import json
import os
import re
import sys
import urllib.request

from playwright.sync_api import sync_playwright

URL = os.environ["BOOKORBIT_URL"]


def push_progress(document: str, fraction: float) -> None:
    key = hashlib.md5(os.environ["KOSYNC_PASSWORD"].encode()).hexdigest()
    body = json.dumps({"document": document, "percentage": fraction, "device": "SyncMark", "device_id": "syncmark-e2e-web"}).encode()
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


def visible_sections(page) -> list[str]:
    """Section headings ("Chapter 3", "Notes", ...) of paragraphs laid out in the viewport."""
    found = []
    width, height = page.viewport_size["width"], page.viewport_size["height"]
    for frame in page.frames:
        try:
            for el in frame.locator("h1, p").all():
                box = el.bounding_box()
                if not box or box["width"] == 0 or not (0 <= box["x"] < width and 0 <= box["y"] < height):
                    continue
                m = re.match(r"([A-Za-z ]+?(?: \d+)?)(?:,|$)", el.inner_text().strip())
                if m and m.group(1) not in found:
                    found.append(m.group(1))
        except Exception:
            continue
    return found


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--book", default="BOOK", help="env prefix of the book (BOOK or LOPSIDED)")
    ap.add_argument("--push", type=float, help="push this percentage first")
    ap.add_argument("--expect-chapter", type=int, required=True)
    ap.add_argument("--exact", action="store_true", help="only that chapter on screen (default: within one)")
    ap.add_argument("--out", default=".")
    args = ap.parse_args()
    env = lambda k: os.environ[f"{args.book}_{k}"]  # noqa: E731

    if args.push is not None:
        push_progress(env("HASH"), args.push / 100)

    with sync_playwright() as p:
        browser = p.chromium.launch()
        page = browser.new_page(viewport={"width": 1280, "height": 900})
        page.goto(f"{URL}/login", wait_until="networkidle")
        page.locator("input[type=text]").fill(os.environ["BOOKORBIT_ADMIN_USER"])
        page.locator("input[type=password]").fill(os.environ["BOOKORBIT_ADMIN_PASSWORD"])
        page.get_by_role("button", name="Sign in").click()
        page.wait_for_url(lambda u: "/login" not in u, timeout=15000)

        page.goto(f"{URL}/read/{env('BOOK_ID')}/{env('FILE_ID')}", wait_until="networkidle")
        page.wait_for_timeout(8000)
        shot = os.path.join(args.out, f"reader-{args.book.lower()}.png")
        page.screenshot(path=shot)
        sections = visible_sections(page)
        pct = re.findall(r"\d+\s?%", page.locator("body").inner_text())
        browser.close()

    print(f"{args.book}: reader shows {sections}; percentages on screen {pct[:3]}; screenshot {shot}")
    chapters = [int(s.split()[-1]) for s in sections if re.fullmatch(r"Chapter \d+", s)]
    near = chapters == [args.expect_chapter] if args.exact else chapters and min(abs(c - args.expect_chapter) for c in chapters) <= 1
    if near and not any(s in ("Notes", "Appendix", "Foreword") for s in sections):
        print(f"PASS: the web reader opened at chapter {args.expect_chapter}")
        return 0
    print(f"FAIL: expected chapter {args.expect_chapter}")
    return 1


if __name__ == "__main__":
    sys.exit(main())
