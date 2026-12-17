# End-to-end tests

Runs SyncMark against a real, throwaway BookOrbit, with no phone or bookmark hardware:

```sh
e2e/run.sh          # ~3 min; needs podman (or docker) and nix
KEEP=1 e2e/run.sh   # leave BookOrbit up at http://127.0.0.1:3399 (admin / SyncMark-e2e-1)
```

| Step | What it proves |
|---|---|
| `bookorbit.sh up` | BookOrbit (pinned `ghcr.io/bookorbit/bookorbit:3.13.0`) + pgvector Postgres start, the setup wizard runs unattended, a library holds the generated test EPUB (`make_epub.sh`), and a KOReader sync user exists |
| Renode `export_frames.robot` | The real firmware (sim build) reads 12 pages in virtual time and logs its sync frames |
| `bookorbit_e2e` (Rust, `--ignored`) | KOReader hash = BookOrbit's; login + catalog; virtual-bookmark reading, the core state machine and the **Renode firmware's frames** each reach BookOrbit: progress round-trips and BookOrbit's recorded reading time grows by exactly what was logged |
| `web/reader_position.py` (Playwright) | After a percentage-only kosync push, BookOrbit's **web reader opens at that position** |
| Story mapping (`make_epub.sh lopsided`) | A paper edition (story on pages 11-250 of 320) lined up with an ebook that has a long foreword, notes and appendix: the EPUB is downloaded, its chapters read, and the last page of the paper story opens the web reader in the ebook's **last chapter** (unmapped, it opens in the notes) |

Not covered: the BLE hop (Renode has no radio), the Flutter UI on a phone, and the KOReader
app itself. Bump `BOOKORBIT_IMAGE` in `bookorbit.sh` to your server's version to test against it.

Findings so far (BookOrbit 3.13.0): a percentage-only update moves the web reader to the start of
the chapter containing that point, and a newer push wins over the reader's own saved position.
Page-stats uploads become reading sessions and count towards the dashboard's weekly time and
streak. Lining up editions by their story (first chapter start, last chapter end) puts the end of
the paper story in the ebook's last chapter, where a plain page ratio lands in the notes.
