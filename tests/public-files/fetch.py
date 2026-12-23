#!/usr/bin/env python3
"""Fetches the files listed in files.tsv into a folder outside git.

    python3 -I tests/public-files/fetch.py FOLDER

A file is kept only if its size and SHA-256 are the listed ones. A file already in the folder is
never overwritten: if it differs from the list, we say so and leave it.
"""

import hashlib
import http.client
import io
import os
import pathlib
import re
import sys
import tempfile
import urllib.parse
import urllib.request
import zipfile
import zlib

LIST = pathlib.Path(__file__).resolve().with_name("files.tsv")
COLUMNS = ["name", "url", "member", "license", "credit", "sha256", "bytes", "expect", "detail", "note"]
# No listed file or archive is larger than this.
LARGEST = 200 * 1024 * 1024
# No separators, no leading dot: a name can only be a file right in the folder.
NAME = re.compile(r"[A-Za-z0-9_][A-Za-z0-9._~-]{0,250}\.skp")


class Refused(Exception):
    pass


def https(url):
    if urllib.parse.urlsplit(url).scheme != "https":
        raise Refused(f"not an https address: {url}")
    return url


class HttpsOnly(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, request, file, code, message, headers, url):
        https(url)
        return super().redirect_request(request, file, code, message, headers, url)


def download(url, limit):
    """The bytes at `url`, refused if there are more than `limit`."""
    opener = urllib.request.build_opener(HttpsOnly)
    request = urllib.request.Request(https(url), headers={"User-Agent": "file-fetcher"})
    with opener.open(request, timeout=120) as response:
        data = bytearray()
        while True:
            chunk = response.read(1 << 20)
            if not chunk:
                return bytes(data)
            data += chunk
            if len(data) > limit:
                raise Refused(f"more than {limit} bytes")


def rows():
    lines = LIST.read_text(encoding="utf-8").splitlines()
    if not lines or lines[0].split("\t") != COLUMNS:
        raise Refused("files.tsv does not have the expected columns")
    for line in lines[1:]:
        cells = line.split("\t")
        if len(cells) != len(COLUMNS):
            raise Refused(f"short or long line in files.tsv: {line!r}")
        row = dict(zip(COLUMNS, cells))
        if not NAME.fullmatch(row["name"]):
            raise Refused(f"unsafe file name: {row['name']!r}")
        if not re.fullmatch(r"[0-9a-f]{64}", row["sha256"]):
            raise Refused(f"{row['name']}: not a SHA-256")
        if not re.fullmatch(r"[0-9]{1,10}", row["bytes"]) or int(row["bytes"]) > LARGEST:
            raise Refused(f"{row['name']}: bad size")
        https(row["url"])
        yield row


def matches(data, row):
    return len(data) == int(row["bytes"]) and hashlib.sha256(data).hexdigest() == row["sha256"]


def fetch(row, folder, archives):
    """Puts one file in the folder. Returns False if it was already there."""
    target = folder / row["name"]
    size = int(row["bytes"])
    if os.path.lexists(target):
        if target.is_symlink() or not target.is_file():
            raise Refused("something else than a file has this name; left as it is")
        if target.stat().st_size != size or not matches(target.read_bytes(), row):
            raise Refused("the file in the folder differs from the list; left as it is")
        return False
    if row["member"]:
        url = row["url"]
        if url not in archives:
            archives[url] = download(url, LARGEST)
        with zipfile.ZipFile(io.BytesIO(archives[url])) as archive:
            # Read the one entry we name. Nothing is unpacked to disk under its own name.
            with archive.open(row["member"]) as entry:
                data = entry.read(size + 1)
    else:
        data = download(row["url"], size)
    if not matches(data, row):
        raise Refused("what the address serves is not the listed file; not kept")
    handle, partial = tempfile.mkstemp(dir=folder, suffix=".part")
    try:
        with os.fdopen(handle, "wb") as out:
            out.write(data)
        os.replace(partial, target)
    finally:
        if os.path.exists(partial):
            os.remove(partial)
    return True


def main(arguments):
    if len(arguments) != 1:
        print(__doc__, file=sys.stderr)
        return 2
    folder = pathlib.Path(arguments[0]).resolve()
    if any((place / ".git").exists() for place in [folder, *folder.parents]):
        print(f"{folder} is inside a git repository. Choose a folder outside git.", file=sys.stderr)
        return 2
    folder.mkdir(parents=True, exist_ok=True)
    archives, failed, fetched, present = {}, 0, 0, 0
    for row in list(rows()):
        try:
            if fetch(row, folder, archives):
                fetched += 1
                print(f"fetched {row['name']}", flush=True)
            else:
                present += 1
        except (Refused, OSError, KeyError, RuntimeError, http.client.HTTPException,
                zipfile.BadZipFile, zlib.error, EOFError) as why:
            failed += 1
            print(f"FAILED {row['name']}: {why}", file=sys.stderr, flush=True)
    print(f"{fetched} fetched, {present} already there, {failed} failed")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
