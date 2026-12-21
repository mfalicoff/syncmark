#!/usr/bin/env bash
# Generate small, deterministic EPUB 3 test books.
#   make_epub.sh OUT.epub            # "SyncMark Test Book": 30 equal chapters and a cover
#   make_epub.sh OUT.epub lopsided   # "SyncMark Lopsided Edition": a long foreword, 20 chapters,
#                                    # then long notes and an appendix (for story mapping tests)
#   make_epub.sh OUT.epub long       # "SyncMark Long Chapters": 8 chapters of 30-200 numbered
#                                    # paragraphs inside nested divs; the even chapters carry
#                                    # heavy inline markup, so file size and text amount differ
#                                    # (for mid-chapter position tests)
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
elif [ "$kind" = long ]; then
  title="SyncMark Long Chapters"
  uid="urn:uuid:5b1d0000-6a1f-4c3e-9c2b-53796e634d6d"
  sections+=("title|Title Page|1")
  n=0
  for paragraphs in 40 120 60 200 30 150 80 100; do
    n=$((n + 1))
    sections+=("$(printf 'ch%02d' "$n")|Chapter $n|$paragraphs")
  done
  sections+=("notes|Notes|40")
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

# The even book has a cover (a small lime gradient PNG, fixed bytes) so BookOrbit serves a
# thumbnail; the lopsided one has none.
cover_meta=""
if [ "$kind" != lopsided ]; then
  base64 -d > OEBPS/cover.png <<'PNG'
iVBORw0KGgoAAAANSUhEUgAAAHgAAAC0CAMAAABokBgvAAACHFBMVEXG9DLF8zLE8jLD8THD8DHC7zHB7jHA7TG/7DG+6zC96jC8
6TC86DC75jC65S+55C+44y+34i+24S+24C+13y603i6z3S6y3C6x2y6w2i6v2S2v2C2u1y2t1i2s1S2r1Cyq0yyp0iyp0Syo0Cyn
zyymziulzSukyyujyiuiySuiyCqhxyqgxiqfxSqexCqdwyqcwimcwSmbwCmavymZvimYvSmXvCiWuyiWuiiVuSiUuCiTtyeStieR
tSeQtCePsyePsSeOsCaNryaMriaLrSaKrCaJqyWJqiWIqSWHqCWGpyWFpiWEpSSDpCSCoySCoiSBoSSAoCR/nyN+niN9nSN8nCN8
myN7miJ6mSJ5mCJ4liJ3lSJ2lCJ1kyF1kiF0kSFzkCFyjyFxjiBwjSBvjCBviyBuiiBtiSBsiB9rhx9qhh9phR9ohB9ogx9ngh5m
gR5lgB5kfx5jfh5ifR1iex1heh1geR1feB1edx1ddhxcdRxbdBxbcxxachxZcRtYcBtXbxtWbhtVbRtVbBtUaxpTahpSaRpRaBpQ
ZxpPZhpPZRlOZBlNYxlMYRlLYBlKXxhJXhhIXRhIXBhHWxhGWhhFWRdEWBdDVxdCVhdCVRdBVBZAUxY/UhY+URY9UBY8TxY7ThU7
TRU6TBU5SxU4ShU3SRU2SBQ1RhQ1RRQ0RBQzQxQyQhMxQRMwQBMvPxMuPhMuPRMtPBIsOxIrOhK6v763AAABwElEQVR42sXBh0II
AAAA0UsZpakoGSUtWYWMZFSKop1sIZVkFlmRSiIklBWhZEXWD/YZ9x5YAiTMkBAoIUjCTAmzJMyWMEdCsIQQCXMlhEoIkxAuIUJC
pIQoCfMkREuIkTBfwgIJsRLiJCyUEC9hkYTFEpZIWCohQUKihGUSkiQsl5AsIUVCqoQ0CekSVkjIkLBSwioJqyWskbBWQqaELAnr
JKyXsEFCtoSNEjZJ2Cxhi4QcCVsl5ErYJmG7hB0SdkrIk5AvoUDCLgmFEook7JawR0KxhBIJeyXsk1AqoUxCuYQKCZUSqiRUS6iR
sF9CrYQDEg5KOCThsIQjEo5KOCbhuIQ6CScknJRwSkK9hNMSGiQ0SmiScEZCs4SzEloknJNwXsIFCRclXJJwWUKrhDYJVyRcldAu
4ZqE6xJuSLgp4ZaEDgm3JdyR0CnhroQuCd0SeiTck9Ar4b6EPgkPJDyU0C/hkYTHEp5IGJDwVMKghGcSnkt4IWFIwrCElxJeSXgt
4Y2EtxJGJLyT8F7CqIQPEj5K+CRhTMK4hM8SJiR8kfBVwjcJ3yX8kDAp4aeEXxKmJPyW8EfCXwn/JPyXTAPvQYFE3gn6ywAAAABJ
RU5ErkJggg==
PNG
  manifest+='<item id="cover-image" href="cover.png" media-type="image/png" properties="cover-image"/>'
  cover_meta='<meta name="cover" content="cover-image"/>'
fi
text="SyncMark test text: the quick brown fox jumps over the lazy dog while the bookmark counts pages, one press at a time, and the reader keeps reading until the chapter ends."
# The long book's even chapters wrap every word in a styled span, as converted ebooks often do:
# several times the bytes for the same text.
heavy_text=$(sed -E 's#([^ ]+)#<span class="w">\1</span>#g' <<<"$text")
for section in "${sections[@]}"; do
  IFS='|' read -r id heading paragraphs <<<"$section"
  {
    echo '<?xml version="1.0" encoding="UTF-8"?>'
    echo '<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">'
    if [ "$kind" = long ]; then
      body=$text
      case $id in ch02|ch04|ch06|ch08) body=$heavy_text ;; esac
      echo "<head><title>$heading</title></head><body><div class=\"chapter\"><h1>$heading</h1><div class=\"text\">"
      for p in $(seq 1 "$paragraphs"); do
        echo "<p><em>$heading, paragraph $p.</em> $body</p>"
      done
      echo '</div></div></body></html>'
    else
      echo "<head><title>$heading</title></head><body><h1>$heading</h1>"
      for p in $(seq 1 "$paragraphs"); do
        echo "<p>$heading, paragraph $p. $text</p>"
      done
      echo '</body></html>'
    fi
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
    $cover_meta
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
