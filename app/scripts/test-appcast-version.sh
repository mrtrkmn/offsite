#!/bin/sh
# Test for app/scripts/appcast-version.sh. Run from the repository root.
set -u
T="$(mktemp -d)"; trap 'rm -rf "$T"' EXIT
fail=0
check() { if [ "$1" = "$2" ]; then echo "ok   $3"; else echo "FAIL $3: got '$1', want '$2'"; fail=1; fi; }
cat > "$T/element.xml" <<'X'
<rss xmlns:sparkle="http://www.andymatuschak.org/xml-namespaces/sparkle"><channel><item>
<title>0.3.0</title><sparkle:version>202612111300</sparkle:version><sparkle:shortVersionString>0.3.0</sparkle:shortVersionString>
<enclosure url="https://example.com/a.zip" length="1" type="application/octet-stream" sparkle:edSignature="x"/>
</item></channel></rss>
X
cat > "$T/attribute.xml" <<'X'
<rss xmlns:sparkle="http://www.andymatuschak.org/xml-namespaces/sparkle"><channel><item>
<enclosure url="https://example.com/a.zip" sparkle:version="202612111301" sparkle:shortVersionString="0.3.0" length="1"/>
</item></channel></rss>
X
echo '<rss><channel></channel></rss>' > "$T/empty.xml"
check "$(app/scripts/appcast-version.sh "$T/element.xml")" 202612111300 "reads the element form"
check "$(app/scripts/appcast-version.sh "$T/attribute.xml")" 202612111301 "reads the attribute form"
app/scripts/appcast-version.sh "$T/empty.xml" >/dev/null 2>&1; check "$?" 1 "exits 1 without a version"
app/scripts/appcast-version.sh "$T/missing.xml" >/dev/null 2>&1; check "$?" 1 "exits 1 for a missing file"
exit $fail
