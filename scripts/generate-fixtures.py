#!/usr/bin/env python3
"""Generate deterministic, fictional Atom fixtures using only Python's stdlib.

Run with --check to validate XML/core fields and detect stale generated files.
These are development assets, not a production feed parser or cache format.
"""

import argparse
from datetime import datetime, timedelta, timezone
from html.parser import HTMLParser
import json
import re
import shlex
from pathlib import Path
import xml.etree.ElementTree as ET
from urllib.parse import urljoin, urlsplit

ROOT = Path(__file__).resolve().parents[1] / "fixtures"
ATOM = "http://www.w3.org/2005/Atom"
XHTML = "http://www.w3.org/1999/xhtml"
MEDIA = "http://search.yahoo.com/mrss/"
ET.register_namespace("", ATOM)
ET.register_namespace("xhtml", XHTML)
ET.register_namespace("media", MEDIA)
BASE = "http://127.0.0.1:8765"
EPOCH = datetime(2026, 10, 1, 12, tzinfo=timezone.utc)

# Names, people, stories, and publishers are fictional.
SPECS = [
    ("world-dispatch", "World Dispatch", "World", "summary", [
        "Coastal towns share a new flood-warning network",
        "Night trains return to the northern route",
        "A library that travels between border towns",
        "Public maps help residents track summer heat",
        "The long work of restoring a wetland",
        "Community kitchens compare notes across cities",
        "A repair cooperative opens its doors",
        "What a quieter street sounds like",
    ]),
    ("city-desk", "City Desk", "World", "html-summary", [
        "The station square will reopen on Saturday",
        "A short guide to the new bus routes",
        "Council publishes its winter shelter plan",
        "How the neighbourhood tool library works",
        "Market traders prepare for the rainy season",
    ]),
    ("systems-notebook", "Systems Notebook", "Tech", "html", [
        "Give the terminal back when you leave",
        "Small commands, useful boundaries",
        "Reading state is not feed metadata",
        "A configuration file should be readable",
        "Choosing stable identities for changing documents",
        "A failed refresh is not an empty feed",
        "Designing the quiet path through an interface",
        "Why a summary should stay a summary",
        "Unicode is not measured in bytes",
        "Cache eviction without unread exceptions",
        "A shell is not an argument list",
        "Keep source order under the reader's control",
        "A good error names the broken line",
        "Find in this list, not in the whole library",
        "Opening is different from highlighting",
        "A useful boundary between fetching and drawing",
        "Let the user choose their video player",
        "A long article for checking margins and scrolling",
        "Relative numbers belong beside the list",
        "One key to quit, one key to go back",
    ]),
    ("small-web", "Small Web Letters", "Tech", "xhtml", [
        "A garden is a collection of small decisions",
        "Notes from a site with no tracking",
        "The picture that belongs with this paragraph",
        "Cafés, 雨, and a very small website",
        "A list of things worth keeping simple",
        "Links are enough to make a neighbourhood",
    ]),
    ("workshop-video", "The Workshop Channel", "Tech", "video", [
        "Making a small oak reading stand",
        "Repairing a loose chair joint",
        "A tour of the hand-tool drawer",
        "Five ways to hold an awkward workpiece",
        "Finishing a shelf without rushing",
    ]),
    ("campus-bulletin", "Campus Bulletin", "UBC", "text", [
        "Evening study spaces: this week's opening hours",
        "A lunchtime talk on public-interest technology",
        "Student garden volunteers meet on Friday",
        "Library workshops for a busy term",
        "The campus shuttle changes its weekend stops",
        "A small exhibition in the reading room",
    ]),
    ("research-notes", "Research Field Notes", "UBC", "text", [
        "Measuring rain without losing the notebook",
        "What the river sensors recorded this week",
        "An update is not always a new publication",
        "A title with café, Δ, 日本語, and ampersands & more",
    ]),
    ("empty-feed", "A Quiet Source", "Other", "text", []),
]


# Larger browsing library: each section includes short, busy, and empty feeds.
# Explicit names/topics keep the synthetic sources recognizable when scrolling.
EXTRA_GROUPS = [
    ("Science", [
        ("orbit-notes", "Orbit Notes", "Blog", "html", "Watching the night sky"),
        ("estuary-lab", "Estuary Lab", "Newsletter", "text", "Life in the tidal flats"),
        ("moss-and-microbes", "Moss & Microbes", "Blog", "xhtml", "A closer look at forest soil"),
        ("field-station", "The Northern Field Station", "News", "summary", "Tracking a changing coastline"),
        ("deep-time", "Deep Time Observatory", "Video", "video", "Reading layers of ancient rock"),
        ("open-instruments", "Open Instruments", "Blog", "html", "Building a low-cost rain gauge"),
        ("night-garden", "Night Garden", "Journal", "text", "Pollinators after sunset"),
        ("quiet-telescope", "The Quiet Telescope", "Blog", "text", "Notes between observing seasons"),
    ]),
    ("Music", [
        ("mira-sen", "Mira Sen", "YouTube", "video", "Bowing and phrasing for violin"),
        ("practice-room", "The Practice Room", "Blog", "html", "Making a small practice routine"),
        ("score-notes", "Score Notes", "Newsletter", "text", "Following a theme through a quartet"),
        ("piano-bench", "At the Piano Bench", "YouTube", "video", "Voicing a quiet melody"),
        ("concert-ledger", "The Independent Chamber Music Concert and Recording Ledger", "News", "html-summary", "Listening to a live chamber concert"),
        ("sound-workshop", "Sound Workshop", "Video", "video", "Recording acoustic instruments at home"),
        ("cafe-cadence", "Café Cadence · 音楽", "Blog", "xhtml", "Finding rhythm in an unfamiliar piece"),
        ("silent-metronome", "The Silent Metronome", "Newsletter", "text", "Taking a break from rehearsals"),
    ]),
    ("Outdoors", [
        ("ridge-walks", "Ridge Walks", "Blog", "html", "Planning a short ridge walk"),
        ("trail-conditions", "Trail Conditions", "Bulletin", "summary", "Checking the trail before leaving"),
        ("rain-coast", "Rain Coast Journal", "Journal", "text", "Walking through a rainy forest"),
        ("bike-shed", "The Bike Shed", "YouTube", "video", "Repairing a bicycle on the road"),
        ("map-room", "The Map Room", "Blog", "xhtml", "Reading contours and river crossings"),
        ("camp-kitchen", "Camp Kitchen", "Blog", "html", "Cooking a simple meal outdoors"),
        ("river-watch", "River Watch", "News", "html-summary", "Following the seasonal river level"),
        ("winter-paths", "Winter Paths", "Bulletin", "text", "Waiting for the next walking season"),
    ]),
    ("Culture", [
        ("book-window", "The Book Window", "Newsletter", "text", "Reading a collection of short stories"),
        ("print-studio", "Print Studio", "YouTube", "video", "Making a two-colour print"),
        ("city-archives", "City Archives", "Blog", "xhtml", "Tracing the history of a street"),
        ("table-notes", "Table Notes", "Blog", "html", "Cooking from a handwritten recipe"),
        ("small-screen", "Small Screen Review", "News", "html-summary", "Watching an independent film"),
        ("design-margin", "In the Design Margin", "Journal", "html", "Designing a readable printed page"),
        ("letters-abroad", "Letters from Elsewhere — café, 雨 & Δ", "Blog", "text", "Sending a letter across languages"),
        ("closed-gallery", "The Closed Gallery", "Newsletter", "text", "Preparing the next exhibition"),
    ]),
]
ENTRY_COUNTS = [1, 4, 9, 18, 24, 6, 3, 0]
ANGLES = ["first impressions", "a practical guide", "questions worth asking",
          "a closer look", "lessons from a small experiment", "notes for next time"]
DISPLAY_NAMES = {
    "world-dispatch": "World Dispatch – News",
    "city-desk": "City Desk – News",
    "systems-notebook": "Systems Notebook – Blog",
    "small-web": "Small Web Letters – Blog",
    "workshop-video": "The Workshop – Video",
    "campus-bulletin": "Campus Bulletin – Bulletin",
    "research-notes": "Research Field Notes – Blog",
    "empty-feed": "A Quiet Source – Blog",
}
for section, sources in EXTRA_GROUPS:
    for (slug, title, channel, kind, topic), count in zip(sources, ENTRY_COUNTS):
        titles = [f"{topic}: {ANGLES[(number - 1) % len(ANGLES)]} ({number:02})"
                  for number in range(1, count + 1)]
        SPECS.append((slug, title, section, kind, titles))
        DISPLAY_NAMES[slug] = f"{title} – {channel}"

FULLY_READ = {"city-desk", "trail-conditions"}
FULLY_UNREAD = {"mira-sen"}


def element(parent, name, text=None, **attributes):
    node = ET.SubElement(parent, f"{{{ATOM}}}{name}", attributes)
    node.text = text
    return node


def timestamp(number):
    return (EPOCH + timedelta(days=number)).isoformat().replace("+00:00", "Z")


def entry_id(slug, number):
    return f"urn:praeco:synthetic:{slug}:entry:{number:03}"


def make_feed(spec, updated=False):
    slug, title, _, kind, titles = spec
    feed = ET.Element(f"{{{ATOM}}}feed", {"{http://www.w3.org/XML/1998/namespace}lang": "en"})
    element(feed, "id", f"urn:praeco:synthetic:{slug}")
    element(feed, "title", title)
    element(feed, "subtitle", "Fictional development fixture; not a real publication.")
    element(feed, "updated", timestamp(22 if updated else len(titles)))
    element(feed, "link", href=f"{BASE}/{slug}.xml", rel="self", type="application/atom+xml")
    element(feed, "link", href=f"https://{slug}.example.test/", rel="alternate", type="text/html")
    author = element(feed, "author")
    element(author, "name", f"{title} — fictional editorial team")
    stories = list(enumerate(titles, 1))
    if updated:
        # Same source/IDs, one new entry, an edited retained entry, oldest omitted.
        stories = stories[1:] + [(21, "A fresh entry arrives while you are reading")]
    for number, story in reversed(stories):
        entry = element(feed, "entry")
        element(entry, "id", entry_id(slug, number))
        if updated and number == 20:
            story += " (revised)"
        element(entry, "title", story)
        element(entry, "updated", timestamp(22 if updated and number == 20 else number))
        # Atom updated is mandatory; published is deliberately absent in one case.
        if not (slug == "research-notes" and number == 3):
            element(entry, "published", timestamp(number))
        url = f"https://{slug}.example.test/entries/{number:03}"
        element(entry, "link", href=url, rel="alternate", type="text/html")
        if kind == "summary":
            element(entry, "summary", f"{story}. This fictional source supplies only a short summary and a link. Praeco should not fetch extra article text.", type="text")
        elif kind == "html-summary":
            element(entry, "summary", f"<p>{story}.</p><p>A <strong>summary-only</strong> city bulletin with <em>limited detail</em> and a <a href=\"{url}\">publisher link</a>.</p>", type="html")
        elif kind == "html":
            paragraphs = [
                f"<p>{story}. This is fictional full-text content for testing a focused RSS reader.</p>",
                "<h2>A small, predictable interaction</h2>",
                "<p>The reader chooses a source, opens an entry, and reads. Highlighting is not opening; going back is not quitting.</p>",
                "<blockquote><p>Make the ordinary path pleasant before adding more paths.</p></blockquote>",
                "<ul><li>Keep the user's source order.</li><li>Show clear unread indicators.</li><li>Let external tools handle their specialties.</li></ul>",
                "<pre><code>praeco\n# illustrative text, not a command to execute</code></pre>",
                '<p>Further reading: <a href="/about">about this notebook</a> and '
                '<a href="https://reading.example.test/guide">a reader guide</a>. '
                'Return to the <a href="/about">notebook overview</a>.</p>',
            ]
            if number == 18:
                for part in range(1, 17):
                    paragraphs.append(f"<h2>Observation {part}</h2><p>A long reading view needs comfortable margins and predictable scrolling. A wrapped paragraph is not a new article. Returning to the list should preserve your position, and an update should not interrupt the text in front of you.</p>")
            if updated and number == 20:
                paragraphs.append("<p>Revision: this content changed, but its stable entry ID did not. Read state must survive the update.</p>")
            element(entry, "content", "".join(paragraphs), type="html")
        elif kind == "xhtml":
            content = element(entry, "content", type="xhtml")
            div = ET.SubElement(content, f"{{{XHTML}}}div")
            ET.SubElement(div, f"{{{XHTML}}}p").text = f"{story}. This fictional letter uses Atom's XHTML content form."
            ET.SubElement(div, f"{{{XHTML}}}p").text = "An unhurried page can hold a thought without asking the reader to do anything else."
            if number == 3:
                ET.SubElement(div, f"{{{XHTML}}}img", {"src": "https://images.example.test/garden-plan.png", "alt": "A hand-drawn garden plan with three raised beds"})
                ET.SubElement(div, f"{{{XHTML}}}p").text = "The referenced image is a future image-rendering test, not a resource to fetch in the text-reader milestone."
            link = ET.SubElement(div, f"{{{XHTML}}}a", {"href": f"{url}#notes"})
            link.text = "Notes and references"
        elif kind == "video":
            element(entry, "summary", f"{story}. A fictional twelve-minute video. Praeco displays this description; the user's chosen external program handles playback.\n\nProject notes: https://workshop-notes.example.test/projects/{number:03}", type="text")
            element(entry, "link", href=f"https://media.example.test/{slug}/{number:03}.mp4", rel="enclosure", type="video/mp4", length="12345678")
            group = ET.SubElement(entry, f"{{{MEDIA}}}group")
            ET.SubElement(group, f"{{{MEDIA}}}title").text = story
            ET.SubElement(group, f"{{{MEDIA}}}thumbnail", {"url": f"https://images.example.test/{slug}/{number:03}.jpg"})
        else:
            element(entry, "content", f"{story}.\n\nThis is fictional feed-provided text, available without following the original link.\n\nA few practical details:\n• bring a notebook\n• check the published schedule\n• leave time for a quiet break\n\nText can contain café, Δ, 日本語, <angle brackets>, and ampersands & safely.", type="text")
    ET.indent(feed, space="  ")
    return ET.tostring(feed, encoding="utf-8", xml_declaration=True).decode() + "\n"


class FixtureLinks:
    """Ordered URL references for controlled fixtures, never resources to fetch."""

    def __init__(self, original):
        self.base = original
        self.urls = []
        self.add(original)

    def add(self, href):
        if not href or not href.strip():
            return None
        url = urljoin(self.base, href.strip())
        parsed = urlsplit(url)
        if parsed.scheme not in {"http", "https", "mailto"}:
            return None
        if parsed.scheme in {"http", "https"} and not parsed.netloc:
            return None
        if url not in self.urls:
            self.urls.append(url)
        return self.urls.index(url) + 1

    def extract(self, text):
        for match in re.finditer(r"https?://[^\s<>\"']+", text):
            url = match.group().rstrip(".,;:!?")
            # Keep balanced parentheses in URLs, but not sentence delimiters.
            while url.endswith(")") and url.count(")") > url.count("("):
                url = url[:-1]
            self.add(url)


class FixtureText(HTMLParser):
    """Readable projection of our controlled markup, not a production HTML renderer."""

    def __init__(self, links):
        super().__init__(convert_charrefs=True)
        self.parts = []
        self.pre = False
        self.links = links
        self.anchors = []

    def handle_starttag(self, tag, attrs):
        tag = tag.split(":")[-1]
        attrs = dict(attrs)
        if tag in {"p", "div", "blockquote", "pre", "h1", "h2", "h3", "ul"}:
            self.parts.append("\n\n")
        if tag in {"h1", "h2", "h3"}:
            self.parts.append("## ")
        elif tag == "li":
            self.parts.append("\n• ")
        elif tag == "br":
            self.parts.append("\n")
        elif tag == "img":
            number = self.links.add(attrs.get("src"))
            reference = f" [{number}]" if number is not None else ""
            self.parts.append(f"\n[Image: {attrs.get('alt', 'image')}]{reference}\n")
        elif tag == "a":
            self.anchors.append(self.links.add(attrs.get("href")))
        if tag == "pre":
            self.pre = True

    def handle_endtag(self, tag):
        tag = tag.split(":")[-1]
        if tag == "a" and self.anchors:
            number = self.anchors.pop()
            if number is not None:
                self.parts.append(f"[{number}]")
        if tag in {"p", "div", "blockquote", "pre", "h1", "h2", "h3", "ul"}:
            self.parts.append("\n\n")
        if tag == "pre":
            self.pre = False

    def handle_data(self, data):
        self.links.extract(data)
        if self.pre or data.strip() or (data and "\n" not in data):
            self.parts.append(data if self.pre else re.sub(r"\s+", " ", data))

    def text(self):
        return re.sub(r"\n[ \t]*\n(?:[ \t]*\n)+", "\n\n", "".join(self.parts)).strip()


def ui_library(files, read):
    """Project the fixture URLs/Atom into embedded UI data; no runtime parser choice."""
    sources = []
    section = None
    for line_number, line in enumerate(files["urls"].splitlines(), 1):
        if not line.strip():
            continue
        if line.startswith("#"):
            if not line.startswith("# ") or not line[2:].strip():
                raise ValueError(f"fixtures/urls:{line_number}: use '# Heading'; nested headings are not supported")
            section = line[2:].strip()
            continue
        parts = shlex.split(line)
        slug = Path(urlsplit(parts[0]).path).stem
        feed = ET.fromstring(files[f"atom/{slug}.xml"])
        entries = []
        for entry in feed.findall(f"{{{ATOM}}}entry")[:15]:
            alternate = next(link for link in entry.findall(f"{{{ATOM}}}link") if link.get("rel") == "alternate")
            links = FixtureLinks(alternate.get("href"))
            content = entry.find(f"{{{ATOM}}}content")
            summary_only = content is None
            if summary_only:
                content = entry.find(f"{{{ATOM}}}summary")
            kind = content.get("type", "text")
            if kind == "xhtml":
                markup = ET.tostring(content[0], encoding="unicode")
            else:
                markup = content.text or ""
            if kind in {"html", "xhtml"}:
                renderer = FixtureText(links)
                renderer.feed(markup)
                body = renderer.text()
            else:
                body = markup
                links.extract(body)
            for link in entry.findall(f"{{{ATOM}}}link"):
                links.add(link.get("href"))
            identifier = entry.findtext(f"{{{ATOM}}}id")
            entries.append({
                "id": identifier, "title": entry.findtext(f"{{{ATOM}}}title"),
                "url": alternate.get("href"), "links": links.urls, "body": body,
                "published": entry.findtext(f"{{{ATOM}}}published"),
                "read": identifier in read, "summary_only": summary_only,
            })
        sources.append({"id": slug, "title": parts[1] if len(parts) > 1 else feed.findtext(f"{{{ATOM}}}title"),
                        "section": section, "entries": entries})
    return json.dumps(sources, ensure_ascii=False, indent=2) + "\n"


def generated_files():
    files = {}
    index = []
    for spec in SPECS:
        slug, title, section, kind, titles = spec
        files[f"atom/{slug}.xml"] = make_feed(spec)
        index.append({"file": f"atom/{slug}.xml", "title": title, "section": section,
                      "entries": len(titles), "content_kind": kind})
    systems = next(spec for spec in SPECS if spec[0] == "systems-notebook")
    files["atom/snapshots/systems-notebook-updated.xml"] = make_feed(systems, updated=True)
    files["manifest.json"] = json.dumps({
        "description": "Synthetic data only; counts cover initial feed responses before 15-entry retention.",
        "feeds": index,
        "snapshots": [{"file": "atom/snapshots/systems-notebook-updated.xml", "entries": 20,
                       "same_source_as": "atom/systems-notebook.xml",
                       "changes": ["Entry 21 added", "Entry 20 revised with stable ID", "Entry 1 omitted"]}],
    }, ensure_ascii=False, indent=2) + "\n"
    # A deliberately separate UI seed: read state is NOT publisher/Atom metadata.
    read = []
    for slug, _, _, _, titles in SPECS:
        for number in range(1, len(titles) + 1):
            if slug in FULLY_READ or (slug not in FULLY_UNREAD and number % 3 == 0):
                read.append(entry_id(slug, number))
    files["reading-state.json"] = json.dumps({
        "description": "Optional synthetic UI seed, not a production persistence format. Unlisted retained entries are unread.",
        "read_entry_ids": read,
    }, indent=2) + "\n"
    urls = []
    previous_section = None
    for slug, _, section, _, _ in SPECS:
        if section != previous_section:
            if urls:
                urls.append("")
            urls.append(f"# {section}")
            previous_section = section
        urls.append(f'{BASE}/{slug}.xml "{DISPLAY_NAMES[slug]}"')
    files["urls"] = "\n".join(urls) + "\n"
    files["ui-library.json"] = ui_library(files, set(read))
    return files


def validate(files):
    seen_ids = set()
    for name, data in files.items():
        if not name.endswith(".xml"):
            continue
        feed = ET.fromstring(data)
        assert feed.tag == f"{{{ATOM}}}feed", name
        for node in [feed, *feed.findall(f"{{{ATOM}}}entry")]:
            for field in ("id", "title", "updated"):
                assert node.findtext(f"{{{ATOM}}}{field}"), (name, field)
            datetime.fromisoformat(node.findtext(f"{{{ATOM}}}updated").replace("Z", "+00:00"))
        entries = feed.findall(f"{{{ATOM}}}entry")
        ids = [entry.findtext(f"{{{ATOM}}}id") for entry in entries]
        assert len(ids) == len(set(ids)), (name, "duplicate entry IDs")
        if "/snapshots/" not in name:
            assert not seen_ids.intersection(ids), (name, "cross-source ID collision")
            seen_ids.update(ids)
    manifest = json.loads(files["manifest.json"])
    for source in manifest["feeds"] + manifest["snapshots"]:
        feed = ET.fromstring(files[source["file"]])
        assert len(feed.findall(f"{{{ATOM}}}entry")) == source["entries"], source
    seed = json.loads(files["reading-state.json"])
    assert set(seed["read_entry_ids"]) <= seen_ids
    library = json.loads(files["ui-library.json"])
    assert len(library) == len(SPECS) == 40
    assert [source["id"] for source in library] == [spec[0] for spec in SPECS]
    assert [source["title"] for source in library] == [DISPLAY_NAMES[spec[0]] for spec in SPECS]
    assert sum(len(source["entries"]) for source in library) == sum(min(15, len(spec[4])) for spec in SPECS)
    assert all(entry["read"] == (entry["id"] in seed["read_entry_ids"])
               for source in library for entry in source["entries"])
    assert len({source["section"] for source in library}) == 8
    assert sum(not source["entries"] for source in library) == 5
    for source in library:
        for entry in source["entries"]:
            assert entry["links"][0] == entry["url"]
            assert len(entry["links"]) == len(set(entry["links"]))
            for reference in re.findall(r"\[(\d+)\]", entry["body"]):
                assert 1 <= int(reference) <= len(entry["links"])
    assert all(len(source["entries"]) <= 15 for source in library)
    assert all(source["section"] is None or isinstance(source["section"], str) for source in library)
    assert [source["section"] for source in library] == [source["section"] for source in manifest["feeds"]]
    original = ET.fromstring(files["atom/systems-notebook.xml"])
    revised = ET.fromstring(files["atom/snapshots/systems-notebook-updated.xml"])
    def entry_map(feed):
        return {node.findtext(f"{{{ATOM}}}id"): node for node in feed.findall(f"{{{ATOM}}}entry")}
    before, after = entry_map(original), entry_map(revised)
    assert set(after) - set(before) == {entry_id("systems-notebook", 21)}
    assert set(before) - set(after) == {entry_id("systems-notebook", 1)}
    edited_id = entry_id("systems-notebook", 20)
    assert before[edited_id].findtext(f"{{{ATOM}}}title") != after[edited_id].findtext(f"{{{ATOM}}}title")
    assert before[edited_id].findtext(f"{{{ATOM}}}published") == after[edited_id].findtext(f"{{{ATOM}}}published")
    assert revised.findtext(f"{{{ATOM}}}updated") > original.findtext(f"{{{ATOM}}}updated")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="validate and compare; do not write")
    args = parser.parse_args()
    files = generated_files()
    validate(files)
    if args.check:
        stale = [str(ROOT / name) for name, content in files.items()
                 if not (ROOT / name).exists() or (ROOT / name).read_text(encoding="utf-8") != content]
        if stale:
            parser.exit(1, "Missing/stale fixtures; run scripts/generate-fixtures.py:\n" + "\n".join(stale) + "\n")
        print(f"Checked {len(SPECS) + 1} Atom documents ({len(SPECS)} sources, "
              f"{sum(len(spec[4]) for spec in SPECS)} initial entries), manifest, "
              "read-state seed, URLs file, and embedded UI projection.")
    else:
        for name, content in files.items():
            path = ROOT / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(content, encoding="utf-8")
        print(f"Generated {len(files)} deterministic fixture files under {ROOT}.")


if __name__ == "__main__":
    main()
