#!/usr/bin/env python3
"""Validate the actual static build: local links, anchors and raw/LLM actions."""
import argparse
from html.parser import HTMLParser
import gzip
import hashlib
import json
from pathlib import Path
import re
from urllib.parse import unquote, urljoin, urlsplit

parser = argparse.ArgumentParser()
parser.add_argument("--dist", type=Path, default=Path(__file__).resolve().parent.parent / "dist")
parser.add_argument("--origin", default="https://sema.cortex.a2olabs.com")
parser.add_argument("--evidence", type=Path, required=True)
args = parser.parse_args()
dist = args.dist.resolve()
origin = urlsplit(args.origin)

class Page(HTMLParser):
    def __init__(self, text):
        super().__init__(convert_charrefs=True)
        self.ids = set()
        self.links = []
        self.feed(text)
    def handle_starttag(self, tag, attrs):
        attrs = dict(attrs)
        if "id" in attrs:
            self.ids.add(attrs["id"])
        for attribute in ("href", "src"):
            if attribute in attrs:
                self.links.append(attrs[attribute])

def target(url_path):
    relative = unquote(url_path).lstrip("/")
    candidate = dist / relative
    if not candidate.resolve().is_relative_to(dist):
        raise ValueError(f"Escaping site path: {url_path}")
    for file in (candidate, candidate / "index.html", Path(str(candidate) + ".html")):
        if file.is_file():
            return file
    return None

pages = {file: Page(file.read_text()) for file in dist.rglob("*.html")}
if not pages:
    raise SystemExit("No built HTML pages found; run the actual build first")
errors = []
links = 0
for file, page in pages.items():
    route = "/" + file.relative_to(dist).as_posix()
    if route.endswith("index.html"):
        route = route[:-10]
    for link in page.links:
        absolute = urlsplit(urljoin(args.origin + route, link))
        if absolute.scheme not in ("http", "https") or absolute.netloc != origin.netloc:
            continue
        links += 1
        destination = target(absolute.path)
        if destination is None:
            errors.append(f"{route}: missing {link}")
        elif absolute.fragment and destination.suffix == ".html":
            destination_page = pages[destination]
            if unquote(absolute.fragment) not in destination_page.ids:
                errors.append(f"{route}: missing anchor {link}")

for route in ("/index.md", "/install-skill.md", "/llms.txt", "/llms-full.txt", "/skills/sema-language/SKILL.md", "/playground/"):
    if target(route) is None:
        errors.append(f"required action route missing: {route}")
for route in ("/index.md", "/install-skill.md"):
    file = target(route)
    if file:
        text = file.read_text()
        if not re.search(r"^# .+", text, re.M) or re.search(r"^\s*(?:import .*@astrojs|</?(?:Card|CardGrid|Tabs|TabItem|LinkButton|LinkCard)\b)", text, re.M):
            errors.append(f"{route}: raw Markdown loses the title or exposes MDX presentation")
index = target("/llms.txt")
if index:
    text = index.read_text()
    for required in ("/index.md", "/install-skill.md", "## Quick reference"):
        if required not in text:
            errors.append(f"llms index missing {required}")
full = target("/llms-full.txt")
if full and full.stat().st_size > 2_000_000:
    errors.append("LLM guide corpus exceeds the reviewed 2 MB bound")

def sha256(data):
    return hashlib.sha256(data).hexdigest()

def valid_public_module_id(value):
    if not isinstance(value, str):
        return False
    if re.fullmatch(r"(?:[a-z][a-z0-9-]*:)+[A-Za-z0-9_.-]+(?:/[A-Za-z0-9_.-]+)*", value):
        return True
    return bool(re.fullmatch(r"(?:[A-Za-z0-9_@.-]+/)*[A-Za-z0-9_@.-]+(?:\?[A-Za-z0-9_=&.:%-]+)?", value)) and not any(
        part in (".", "..") for part in re.split(r"[/?]", value)
    )

def validate_asset_provenance(asset, generated, source, lock):
    modules = asset.get("modules")
    if not isinstance(modules, list) or not modules or not all(valid_public_module_id(module) for module in modules):
        raise ValueError(f"Missing or nonportable browser module provenance: {asset.get('file')}")
    provenance = asset.get("provenance")
    if not isinstance(provenance, dict):
        raise ValueError("Missing browser asset provenance kind")
    if provenance.get("kind") == "bundle-chunk":
        if provenance.get("phase") not in ("generate-bundle-final", "write-bundle-final") or provenance != {
            "kind": "bundle-chunk", "phase": provenance["phase"], "file": asset["file"]
        }:
            raise ValueError("Browser chunk is not bound to a final bundle stage")
        return
    if provenance.get("kind") != "generated-js":
        raise ValueError("Unknown browser asset provenance kind")
    rule = next((entry for entry in generated if entry["sha256"] == asset["sha256"]), None)
    if not rule or modules != rule["modules"] or provenance != {
        "kind": "generated-js", "recipe": rule["recipe"], "sources": rule["sources"]
    } or (dist / asset["file"]).stat().st_size != rule["bytes"]:
        raise ValueError("Generated browser asset lacks its exact authenticated recipe")
    if not rule["sources"] or not rule["recipe"] or any(module not in {entry["path"] for entry in rule["sources"]} for module in modules):
        raise ValueError("Generated browser module has no primary source")
    for entry in rule["sources"]:
        if not valid_public_module_id(entry["path"]) or not entry["path"].startswith(entry["packageKey"] + "/"):
            raise ValueError("Invalid generated browser asset source path")
        package = lock["packages"].get(entry["packageKey"])
        if not package or package["version"] != entry["version"] or package["integrity"] != entry["integrity"]:
            raise ValueError("Generated browser asset lock identity changed")
        if sha256((source / entry["path"]).read_bytes()) != entry["sha256"]:
            raise ValueError("Generated browser asset primary member changed")

def validate_search():
    """Bind canonical routes, exact source bytes and actual public worker assets."""
    source = Path(__file__).resolve().parent.parent
    index_file = dist / "search/index.json"
    manifest_file = dist / "search/manifest.json"
    notice_file = dist / "search/NOTICE.txt"
    if not all(file.is_file() for file in (index_file, manifest_file, notice_file)):
        raise ValueError("Search index, build manifest or full MiniSearch notice missing")
    raw = index_file.read_bytes()
    if len(raw) > 16 * 1024 * 1024:
        raise ValueError("Search index exceeds 16 MiB")
    payload = json.loads(raw)
    manifest = json.loads(manifest_file.read_bytes())
    if payload["schema"] != "sema.docs-search/v1" or manifest["schema"] != payload["schema"]:
        raise ValueError("Search schema mismatch")
    if manifest["index"] != {"path": "search/index.json", "sha256": sha256(raw), "bytes": len(raw)}:
        raise ValueError("Search index bytes do not match build manifest")
    expected_sources = {
        file.relative_to(source).as_posix()
        for folder in ("src", "scripts")
        for file in (source / folder).rglob("*") if file.is_file()
    } | {"astro.config.mjs", "package.json", "package-lock.json"}
    if {entry["path"] for entry in manifest["inputs"]} != expected_sources:
        raise ValueError("Search source inventory is incomplete or stale")
    if len(manifest["inputs"]) != len(expected_sources):
        raise ValueError("Duplicate search source inputs")
    for entry in manifest["inputs"]:
        file = source / entry["path"]
        if file.is_symlink() or sha256(file.read_bytes()) != entry["sha256"]:
            raise ValueError(f"Changed search source input: {entry['path']}")
    source_digest = sha256(json.dumps(manifest["inputs"], ensure_ascii=False, separators=(",", ":")).encode())
    if source_digest != manifest["sourceDigest"] or source_digest != payload["sourceDigest"]:
        raise ValueError("Search source digest mismatch")
    records = payload["index"]["storedFields"]
    count = payload["documentCount"]
    if not isinstance(count, int) or not 1 <= count <= 12000 or count != len(records) or count != manifest["documentCount"]:
        raise ValueError("Search record count mismatch or bound exceeded")
    page_routes = {}
    for entry in manifest["pages"]:
        file = target(entry["url"])
        if file is None or file.relative_to(dist).as_posix() != entry["file"] or sha256(file.read_bytes()) != entry["sha256"]:
            raise ValueError(f"Changed canonical search page: {entry['url']}")
        if entry["url"] in page_routes:
            raise ValueError("Duplicate canonical search page")
        page_routes[entry["url"]] = file
    if not page_routes:
        raise ValueError("Empty canonical search page inventory")
    covered = set()
    for record in records.values():
        if any(not isinstance(record.get(key), str) for key in ("title", "topic", "section", "url", "text")) or len(record["text"]) > 2400:
            raise ValueError("Invalid search record or section bound exceeded")
        if any(len(record[key]) > 512 for key in ("title", "topic", "section")) or len(record["url"]) > 2048:
            raise ValueError("Search label or destination bound exceeded")
        route = urlsplit(record["url"])
        if route.scheme or route.netloc or route.query or route.path not in page_routes:
            raise ValueError(f"Noncanonical search target: {record['url']}")
        if "/legal/" in route.path:
            raise ValueError("Legal bulk leaked into search")
        page = pages[page_routes[route.path]]
        if route.fragment and unquote(route.fragment) not in page.ids:
            raise ValueError(f"Missing search heading anchor: {record['url']}")
        covered.add(route.path)
    if covered != set(page_routes):
        raise ValueError("Canonical pages missing from search")
    assets = {entry["file"]: entry for entry in manifest["assets"]}
    if len(assets) != len(manifest["assets"]):
        raise ValueError("Duplicate public JavaScript asset provenance")
    generated_document = json.loads((source / "scripts/search-generated-assets.json").read_bytes())
    if generated_document["schema"] != "sema.generated-browser-assets/v1":
        raise ValueError("Unknown generated browser asset recipe schema")
    lock = json.loads((source / "package-lock.json").read_bytes())
    public_assets = {}
    for file in dist.rglob("*"):
        if not file.is_file():
            continue
        relative = file.relative_to(dist).as_posix()
        if file.is_symlink() or re.search(r"pagefind|\.wasm(?:\.|$)", relative, re.I):
            raise ValueError(f"Retired search or symlink asset: {relative}")
        content = file.read_bytes()
        if file.suffix == ".gz":
            content = gzip.decompress(content)
        if content.startswith(b"\0asm"):
            raise ValueError(f"Unexpected public WASM payload: {relative}")
        if re.search(r"\.(?:js|mjs|css)(?:\.gz)?$", relative):
            if re.search(rb"pagefind|pagefind_microjson", content, re.I):
                raise ValueError(f"Retired search implementation in {relative}")
        if file.suffix in (".js", ".mjs"):
            if relative not in assets or assets[relative]["sha256"] != sha256(content):
                raise ValueError(f"Unmapped or changed browser asset: {relative}")
            validate_asset_provenance(assets[relative], generated_document["assets"], source, lock)
            public_assets[relative] = sha256(content)
    if set(public_assets) != set(assets):
        raise ValueError("Browser asset manifest differs from public output")
    modules = [module for asset in assets.values() for module in asset["modules"]]
    if not any("node_modules/minisearch/" in module for module in modules):
        raise ValueError("MiniSearch worker has no module provenance")
    if any(re.search(r"(?:^|/)(?:@pagefind|pagefind|parse5|entities)(?:/|$)", module) for module in modules):
        raise ValueError("Retired search or private HTML parser included in browser")
    for page in pages.values():
        if any(re.search(r"(?:^|/)pagefind(?:/|[.-])", link, re.I) for link in page.links):
            raise ValueError("Public HTML still references a Pagefind loader/index")
    if notice_file.read_bytes() != (source / "public/search/NOTICE.txt").read_bytes():
        raise ValueError("Published search notice differs from reviewed source")
    return {"schema": payload["schema"], "source_sha256": source_digest, "index_sha256": sha256(raw),
            "index_bytes": len(raw), "indexed_pages": len(page_routes), "section_records": count,
            "notice_sha256": sha256(notice_file.read_bytes()), "browser_assets": public_assets,
            "pagefind_payload": "absent", "public_wasm": "absent"}

search_evidence = None
try:
    search_evidence = validate_search()
except (ValueError, KeyError, TypeError, OSError, EOFError) as error:
    errors.append(f"Search: {error}")
report = {"schema": "sema.site-links-evidence/v1", "status": "FAIL" if errors else "PASS", "html_pages": len(pages), "local_links_checked": links, "search": search_evidence, "errors": errors, "scope": "Static same-origin paths/anchors, raw actions, source-bound search and public-asset mapping only; no external URL, browser, contrast, responsive or performance claim."}
args.evidence.parent.mkdir(parents=True, exist_ok=True)
args.evidence.write_text(json.dumps(report, indent=2) + "\n")
if errors:
    raise SystemExit("\n".join(errors))
print(json.dumps(report))
