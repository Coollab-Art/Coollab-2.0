"""Downloads a bug report or feedback the editor sent, from the R2 bucket the
website's `functions/api/feedback.js` stores them in.

`python scripts/fetch_report.py 2026-10-18-1a2b3c4d` downloads that report's
folder into `private/reports/<id>/`, unpacks its gzipped parts next to them
and its project into `project/`, a folder the editor opens (with a cap: the
size a gzip or a zip says it unpacks to can be faked) and prints its
`report.json`. Without an id, it lists the latest reports. `--delete <id>`
deletes the report, from the bucket and here.

Reads a read-only R2 API token from the environment: `COOLLAB_R2_ACCOUNT_ID`,
`COOLLAB_R2_ACCESS_KEY_ID`, `COOLLAB_R2_SECRET_ACCESS_KEY`; `--delete` alone
uses a read-write one, `COOLLAB_R2_WRITE_ACCESS_KEY_ID` and
`COOLLAB_R2_WRITE_SECRET_ACCESS_KEY` (`287-Reading Bug Reports.md`). On Windows, a
variable set for the user but not yet seen by this process (the editor was
not restarted since) is read from the registry.
"""

import argparse
import datetime
import gzip
import hashlib
import hmac
import json
import os
import re
import shutil
import sys
import urllib.error
import urllib.parse
import urllib.request
import xml.etree.ElementTree as ElementTree
import zipfile
from pathlib import Path

BUCKET = "coollab-feedback"
REPORT_ID = re.compile(r"^\d{4}-\d{2}-\d{2}-[0-9a-f]{8}$")
S3_NAMESPACE = {"s3": "http://s3.amazonaws.com/doc/2006-03-01/"}
# The caps `feedback.js` checks the gzip trailers against.
MAX_UNPACKED_BYTES = {"log.txt.gz": 64 * 1024 * 1024, "performance.json.gz": 512 * 1024 * 1024}
MAX_UNPACKED_PROJECT_BYTES = 512 * 1024 * 1024
OUTPUT_FOLDER = Path(__file__).resolve().parent.parent / "private" / "reports"
EXCERPT_CHARS = 100


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("id", nargs="?", help="the report's id, e.g. 2026-10-18-1a2b3c4d; omit it to list the latest")
    parser.add_argument("--latest", type=int, default=10, help="how many reports to list without an id")
    parser.add_argument("--delete", action="store_true", help="delete the report from the bucket, and its local copy")
    args = parser.parse_args()

    account_id = environment("COOLLAB_R2_ACCOUNT_ID")
    reader = R2Client(account_id, environment("COOLLAB_R2_ACCESS_KEY_ID"), environment("COOLLAB_R2_SECRET_ACCESS_KEY"))
    if args.id is None:
        if args.delete:
            sys.exit("--delete takes the id of the one report to delete")
        list_latest(reader, args.latest)
        return
    if not REPORT_ID.match(args.id):
        sys.exit(f"{args.id!r} is not a report id, which looks like 2026-10-18-1a2b3c4d")
    if args.delete:
        writer = R2Client(account_id, environment("COOLLAB_R2_WRITE_ACCESS_KEY_ID"), environment("COOLLAB_R2_WRITE_SECRET_ACCESS_KEY"))
        delete(reader, writer, args.id)
    else:
        download(reader, args.id)


def list_latest(client, count):
    ids = client.list_folders()[-count:]
    for report_id in reversed(ids):
        report = json.loads(client.get(f"{report_id}/report.json"))
        # A report sent from an error's toast says nothing: its error is what it is about.
        message = " ".join((report.get("message") or report.get("about") or "").split())
        if len(message) > EXCERPT_CHARS:
            message = message[:EXCERPT_CHARS] + "..."
        print(f"{report_id}  {report.get('kind', '?'):8}  {report.get('version', '?'):10}  {message}")


def download(client, report_id):
    keys = client.list_keys(f"{report_id}/")
    if not keys:
        sys.exit(f"no report {report_id} in the bucket (reports are deleted after 2 months)")
    folder = OUTPUT_FOLDER / report_id
    folder.mkdir(parents=True, exist_ok=True)
    for key in keys:
        name = key.removeprefix(f"{report_id}/")
        if "/" in name or name in ("", ".", ".."):
            sys.exit(f"unexpected object {key!r} in the report's folder")
        path = folder / name
        path.write_bytes(client.get(key))
        if name.endswith(".gz"):
            unpack(path, MAX_UNPACKED_BYTES.get(name, 64 * 1024 * 1024))
        elif name == "project.zip":
            unpack_project(path, folder / "project")
    print(f"Downloaded into {folder}: {', '.join(sorted(path.name for path in folder.iterdir()))}")
    if (folder / "project").is_dir():
        print(f"Its project opens in the editor: {folder / 'project' / 'project.coollab'}")
    print()
    print((folder / "report.json").read_text(encoding="utf-8"))


def delete(reader, writer, report_id):
    """Deletes every object of the report's folder - and nothing else: the
    folder is named by an id checked whole - then its local copy."""
    keys = reader.list_keys(f"{report_id}/")
    if not keys:
        sys.exit(f"no report {report_id} in the bucket")
    for key in keys:
        writer.delete(key)
    if reader.list_keys(f"{report_id}/"):
        sys.exit(f"{report_id} is still in the bucket after deleting it")
    local = OUTPUT_FOLDER / report_id
    if local.is_dir():
        shutil.rmtree(local)
    print(f"Deleted {report_id}: {', '.join(key.removeprefix(f'{report_id}/') for key in keys)}")


def unpack_project(path, into):
    """Unzips the project folder a bug report carries into `into`, emptied
    first, refusing a name that would land outside it and capping what it
    unpacks."""
    if into.exists():
        shutil.rmtree(into)
    unpacked_bytes = 0
    with zipfile.ZipFile(path) as archive:
        for entry in archive.infolist():
            if entry.is_dir():
                continue
            target = (into / entry.filename).resolve()
            if not target.is_relative_to(into.resolve()):
                sys.exit(f"the project's .zip holds {entry.filename!r}, outside its folder")
            with archive.open(entry) as packed:
                data = packed.read(MAX_UNPACKED_PROJECT_BYTES - unpacked_bytes + 1)
            unpacked_bytes += len(data)
            if unpacked_bytes > MAX_UNPACKED_PROJECT_BYTES:
                sys.exit(f"the project's .zip unpacks to over {MAX_UNPACKED_PROJECT_BYTES // 1024 // 1024} MB")
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_bytes(data)


def unpack(path, max_bytes):
    """Unpacks `path` next to it, stopping at `max_bytes`."""
    with gzip.open(path, "rb") as packed:
        data = packed.read(max_bytes + 1)
    if len(data) > max_bytes:
        print(f"warning: {path.name} unpacks to over {max_bytes // 1024 // 1024} MB, truncated", file=sys.stderr)
        data = data[:max_bytes]
    path.with_suffix("").write_bytes(data)


class R2Client:
    """The calls we need of R2's S3 API - listing, reading, deleting - signed with AWS Signature V4."""

    def __init__(self, account_id, access_key_id, secret_access_key):
        self.host = f"{account_id}.r2.cloudflarestorage.com"
        self.access_key_id = access_key_id
        self.secret_access_key = secret_access_key

    def list_folders(self):
        """The top-level folders, the report ids, oldest first."""
        return [prefix.removesuffix("/") for page in self.list_pages(delimiter="/") for prefix in self.texts(page, "s3:CommonPrefixes/s3:Prefix")]

    def list_keys(self, prefix):
        return [key for page in self.list_pages(prefix=prefix) for key in self.texts(page, "s3:Contents/s3:Key")]

    def list_pages(self, **parameters):
        query = {"list-type": "2", **parameters}
        while True:
            page = ElementTree.fromstring(self.request("", query))
            yield page
            token = page.findtext("s3:NextContinuationToken", namespaces=S3_NAMESPACE)
            if not token:
                return
            query["continuation-token"] = token

    def get(self, key):
        return self.request(key, {})

    def delete(self, key):
        self.request(key, {}, method="DELETE")

    @staticmethod
    def texts(page, path):
        return [element.text for element in page.findall(path, S3_NAMESPACE)]

    def request(self, key, query, method="GET"):
        path = "/" + urllib.parse.quote(f"{BUCKET}/{key}" if key else BUCKET, safe="/-_.~")
        query_string = "&".join(f"{quote(name)}={quote(value)}" for name, value in sorted(query.items()))
        now = datetime.datetime.now(datetime.timezone.utc)
        timestamp = now.strftime("%Y%m%dT%H%M%SZ")
        headers = {"host": self.host, "x-amz-content-sha256": hashlib.sha256(b"").hexdigest(), "x-amz-date": timestamp}
        signed_headers = ";".join(sorted(headers))
        canonical_request = "\n".join([method, path, query_string, *(f"{name}:{headers[name]}" for name in sorted(headers)), "", signed_headers, headers["x-amz-content-sha256"]])
        scope = f"{now:%Y%m%d}/auto/s3/aws4_request"
        string_to_sign = "\n".join(["AWS4-HMAC-SHA256", timestamp, scope, hashlib.sha256(canonical_request.encode()).hexdigest()])
        key_bytes = f"AWS4{self.secret_access_key}".encode()
        for part in (f"{now:%Y%m%d}", "auto", "s3", "aws4_request"):
            key_bytes = hmac.new(key_bytes, part.encode(), hashlib.sha256).digest()
        signature = hmac.new(key_bytes, string_to_sign.encode(), hashlib.sha256).hexdigest()
        headers["authorization"] = f"AWS4-HMAC-SHA256 Credential={self.access_key_id}/{scope}, SignedHeaders={signed_headers}, Signature={signature}"
        url = f"https://{self.host}{path}" + (f"?{query_string}" if query_string else "")
        try:
            with urllib.request.urlopen(urllib.request.Request(url, headers=headers, method=method)) as response:
                return response.read()
        except urllib.error.HTTPError as error:
            sys.exit(f"R2 refused {method} {key or BUCKET}: {error.code} {error.read().decode(errors='replace')}")


def quote(text):
    return urllib.parse.quote(text, safe="-_.~")


def environment(name):
    value = os.environ.get(name)
    if not value and sys.platform == "win32":
        import winreg

        try:
            with winreg.OpenKey(winreg.HKEY_CURRENT_USER, "Environment") as key:
                value, _ = winreg.QueryValueEx(key, name)
        except FileNotFoundError:
            pass
    if not value:
        sys.exit(f"{name} is not set: create a read-only R2 API token for the {BUCKET} bucket (website/README.md)")
    return value


if __name__ == "__main__":
    main()
