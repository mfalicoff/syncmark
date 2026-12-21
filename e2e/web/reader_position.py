"""Does BookOrbit's web reader open at a position SyncMark pushed?

Optionally pushes a kosync update (percentage, plus an xpointer as `progress` if given), then
opens the book in BookOrbit's web reader with Playwright and reports which chapter and which
paragraph are on screen. The test books number their paragraphs ("Chapter 3, paragraph 57.").

Usage (after `e2e/bookorbit.sh up` and `source e2e/.state/env`, inside `nix develop .#e2e`):
    python3 e2e/web/reader_position.py --push 70 --expect-chapter 22        # 30-chapter test book
    python3 e2e/web/reader_position.py --book LOPSIDED --expect-chapter 20  # position already pushed
    python3 e2e/web/reader_position.py --book LONG --expect-chapter 4 --expect-paragraph 120 --within 6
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


def push_progress(document: str, fraction: float, xpointer: str | None) -> None:
    key = hashlib.md5(os.environ["KOSYNC_PASSWORD"].encode()).hexdigest()
    body = {"document": document, "percentage": fraction, "device": "SyncMark", "device_id": "syncmark-e2e-web"}
    if xpointer:
        body["progress"] = xpointer
    req = urllib.request.Request(
        f"{URL}/api/v1/koreader/syncs/progress",
        data=json.dumps(body).encode(),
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


PARAGRAPH = re.compile(r"([A-Za-z ]+?(?: \d+)?), paragraph (\d+)\.")


def visible(page) -> tuple[list[str], list[tuple[str, int]]]:
    """Section headings ("Chapter 3", "Notes", ...) and (section, paragraph number) of the
    headings and paragraphs laid out in the viewport, in reading order."""
    sections, paragraphs = [], []
    width, height = page.viewport_size["width"], page.viewport_size["height"]
    for frame in page.frames:
        try:
            for el in frame.locator("h1, p").all():
                box = el.bounding_box()
                if not box or box["width"] == 0 or not (0 <= box["x"] < width and 0 <= box["y"] < height):
                    continue
                text = el.inner_text().strip()
                m = re.match(r"([A-Za-z ]+?(?: \d+)?)(?:,|$)", text)
                if m and m.group(1) not in sections:
                    sections.append(m.group(1))
                p = PARAGRAPH.match(text)
                if p:
                    paragraphs.append((p.group(1), int(p.group(2))))
        except Exception:
            continue
    return sections, paragraphs


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--book", default="BOOK", help="env prefix of the book (BOOK, LOPSIDED or LONG)")
    ap.add_argument("--push", type=float, help="push this percentage first")
    ap.add_argument("--xpointer", help="with --push, send this as kosync progress")
    ap.add_argument("--expect-chapter", type=int, required=True)
    ap.add_argument("--exact", action="store_true", help="only that chapter on screen (default: within one)")
    ap.add_argument("--expect-paragraph", type=int, help="this paragraph of the chapter must be on screen, give or take --within")
    ap.add_argument("--within", type=int, default=0)
    ap.add_argument("--out", default=".")
    args = ap.parse_args()
    env = lambda k: os.environ[f"{args.book}_{k}"]  # noqa: E731

    if args.push is not None:
        push_progress(env("HASH"), args.push / 100, args.xpointer)

    with sync_playwright() as p:
        browser = p.chromium.launch()
        page = browser.new_page(viewport={"width": 1280, "height": 900})
        # BookOrbit allows 5 logins a minute, and e2e/run.sh signs in more often than that: when
        # a sign-in is refused, wait for the window to pass and try again.
        for attempt in range(3):
            page.goto(f"{URL}/login", wait_until="networkidle")
            page.locator("input[type=text]").fill(os.environ["BOOKORBIT_ADMIN_USER"])
            page.locator("input[type=password]").fill(os.environ["BOOKORBIT_ADMIN_PASSWORD"])
            with page.expect_response(lambda r: r.url.endswith("/auth/login")) as login:
                page.get_by_role("button", name="Sign in").click()
            if login.value.status != 429 or attempt == 2:
                break
            print("login rate-limited; retrying in 65 s")
            page.wait_for_timeout(65000)
        page.wait_for_url(lambda u: "/login" not in u, timeout=15000)

        page.goto(f"{URL}/read/{env('BOOK_ID')}/{env('FILE_ID')}", wait_until="networkidle")
        page.wait_for_timeout(8000)
        shot = os.path.join(args.out, f"reader-{args.book.lower()}.png")
        page.screenshot(path=shot)
        sections, paragraphs = visible(page)
        pct = re.findall(r"\d+\s?%", page.locator("body").inner_text())
        browser.close()

    shown = [f"{s} ¶{n}" for s, n in paragraphs]
    print(f"{args.book}: reader shows {sections}; paragraphs {shown[:1] + shown[-1:]}; percentages on screen {pct[:3]}; screenshot {shot}")
    chapters = [int(s.split()[-1]) for s in sections if re.fullmatch(r"Chapter \d+", s)]
    near = chapters == [args.expect_chapter] if args.exact else chapters and min(abs(c - args.expect_chapter) for c in chapters) <= 1
    ok = bool(near) and not any(s in ("Notes", "Appendix", "Foreword") for s in sections)
    if ok and args.expect_paragraph is not None:
        wanted = f"Chapter {args.expect_chapter}"
        numbers = [n for s, n in paragraphs if s == wanted]
        lo, hi = args.expect_paragraph - args.within, args.expect_paragraph + args.within
        ok = any(lo <= n <= hi for n in numbers) or (numbers and min(numbers) <= lo and max(numbers) >= hi)
        if not ok:
            print(f"FAIL: expected paragraph {args.expect_paragraph} (±{args.within}) of {wanted}, saw {numbers[:1]}..{numbers[-1:]}")
            return 1
    if ok:
        where = f"chapter {args.expect_chapter}" + (f", paragraph {args.expect_paragraph}" if args.expect_paragraph is not None else "")
        print(f"PASS: the web reader opened at {where}")
        return 0
    print(f"FAIL: expected chapter {args.expect_chapter}")
    return 1


if __name__ == "__main__":
    sys.exit(main())
