#!/usr/bin/env bash
# Generate small, deterministic EPUB 3 test books.
#   make_epub.sh OUT.epub            # "SyncMark Test Book": 30 equal chapters
#   make_epub.sh OUT.epub lopsided   # "SyncMark Lopsided Edition": a long foreword, 20 chapters,
#                                    # then long notes and an appendix (for story mapping tests)
set -euo pipefail
out=$(realpath -m "$1")
kind=${2:-even}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"

# Sections as "id|title|paragraphs".
sections=()
if [ "$kind" = lopsided ]; then
  title="SyncMark Lopsided Edition"
  uid="urn:uuid:5b1d0000-6a1f-4c3e-9c2b-53796e634d6c"
  sections+=("title|Title Page|1" "foreword|Foreword|36")
  for n in $(seq 1 20); do sections+=("$(printf 'ch%02d' "$n")|Chapter $n|12"); done
  sections+=("notes|Notes|60" "appendix|Appendix|36")
else
  title="SyncMark Test Book"
  uid="urn:uuid:5b1d0000-6a1f-4c3e-9c2b-53796e634d6b"
  for n in $(seq 1 30); do sections+=("$(printf 'ch%02d' "$n")|Chapter $n|12"); done
fi

printf 'application/epub+zip' > mimetype
mkdir -p META-INF OEBPS
cat > META-INF/container.xml <<'XML'
<?xml version="1.0" encoding="UTF-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles>
</container>
XML

manifest=""; spine=""; nav=""
for section in "${sections[@]}"; do
  IFS='|' read -r id heading paragraphs <<<"$section"
  {
    echo '<?xml version="1.0" encoding="UTF-8"?>'
    echo '<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">'
    echo "<head><title>$heading</title></head><body><h1>$heading</h1>"
    for p in $(seq 1 "$paragraphs"); do
      echo "<p>$heading, paragraph $p. SyncMark test text: the quick brown fox jumps over the lazy dog while the bookmark counts pages, one press at a time, and the reader keeps reading until the chapter ends.</p>"
    done
    echo '</body></html>'
  } > "OEBPS/$id.xhtml"
  manifest+="<item id=\"$id\" href=\"$id.xhtml\" media-type=\"application/xhtml+xml\"/>"
  spine+="<itemref idref=\"$id\"/>"
  nav+="<li><a href=\"$id.xhtml\">$heading</a></li>"
done

cat > OEBPS/nav.xhtml <<XML
<?xml version="1.0" encoding="UTF-8"?>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">
<head><title>Contents</title></head>
<body><nav epub:type="toc"><ol>$nav</ol></nav></body></html>
XML

cat > OEBPS/content.opf <<XML
<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="uid">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier id="uid">$uid</dc:identifier>
    <dc:title>$title</dc:title>
    <dc:creator>SyncMark</dc:creator>
    <dc:language>en</dc:language>
    <meta property="dcterms:modified">2026-01-01T00:00:00Z</meta>
  </metadata>
  <manifest><item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>$manifest</manifest>
  <spine>$spine</spine>
</package>
XML

# Fixed timestamps so the file (and its KOReader hash) is identical on every run.
find . -exec touch -h -d '2026-01-01T00:00:00Z' {} +
rm -f "$out"
zip -X -q -0 "$out" mimetype
zip -X -q -r -9 "$out" META-INF OEBPS
