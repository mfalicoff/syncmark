#!/usr/bin/env bash
# Generate a small, deterministic EPUB 3 test book: 30 chapters of numbered filler text.
# Usage: make_epub.sh OUT.epub
set -euo pipefail
out=$(realpath -m "$1")
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cd "$work"

printf 'application/epub+zip' > mimetype
mkdir -p META-INF OEBPS
cat > META-INF/container.xml <<'XML'
<?xml version="1.0" encoding="UTF-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles>
</container>
XML

manifest=""; spine=""; nav=""
for n in $(seq 1 30); do
  id=$(printf 'ch%02d' "$n")
  {
    echo '<?xml version="1.0" encoding="UTF-8"?>'
    echo '<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">'
    echo "<head><title>Chapter $n</title></head><body><h1>Chapter $n</h1>"
    for p in $(seq 1 12); do
      echo "<p>Chapter $n, paragraph $p. SyncMark test text: the quick brown fox jumps over the lazy dog while the bookmark counts pages, one press at a time, and the reader keeps reading until the chapter ends.</p>"
    done
    echo '</body></html>'
  } > "OEBPS/$id.xhtml"
  manifest+="<item id=\"$id\" href=\"$id.xhtml\" media-type=\"application/xhtml+xml\"/>"
  spine+="<itemref idref=\"$id\"/>"
  nav+="<li><a href=\"$id.xhtml\">Chapter $n</a></li>"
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
    <dc:identifier id="uid">urn:uuid:5b1d0000-6a1f-4c3e-9c2b-53796e634d6b</dc:identifier>
    <dc:title>SyncMark Test Book</dc:title>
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
