"""Download the basis sets of meta-basis from the Basis Set Exchange, unchanged.

Usage: python fetch_basis.py [output folder]
"""

import datetime
import hashlib
import json
import pathlib
import sys
import urllib.parse
import urllib.request
from concurrent.futures import ThreadPoolExecutor

NAMES = [
    "STO-3G", "3-21G", "6-31G", "6-31G*", "6-31G**", "6-31+G*", "6-31++G**",
    "6-311G", "6-311G*", "6-311G**", "6-311++G**",
    "cc-pVDZ", "cc-pVTZ", "def2-SVP", "def2-TZVP", "def2-universal-jfit",
]  # fmt: skip
API = "https://www.basissetexchange.org/api"
LAST_ELEMENT = 36  # krypton


def file_name(name):
    """File names cannot contain "*" on Windows."""
    return name.lower().replace("*", "s").replace("+", "p") + ".json"


def get(path):
    with urllib.request.urlopen(f"{API}/{path}", timeout=60) as response:
        return response.read()


def fetch(name, metadata):
    # The server refuses a request that includes an element the set lacks.
    entry = metadata[name.lower()]
    present = entry["versions"][entry["latest_version"]]["elements"]
    elements = ",".join(z for z in present if int(z) <= LAST_ELEMENT)
    # The slash before "?" matters: without it the server answers with a redirect page.
    return get(f"basis/{urllib.parse.quote(name, safe='')}/format/json/?elements={elements}")


def main():
    default = pathlib.Path(__file__).parents[2] / "crates/meta-basis/data"
    folder = pathlib.Path(sys.argv[1]) if len(sys.argv) > 1 else default
    metadata = {e["display_name"].lower(): e for e in json.loads(get("metadata")).values()}
    with ThreadPoolExecutor(4) as pool:
        downloads = list(pool.map(lambda name: fetch(name, metadata), NAMES))

    rows = []
    for name, data in zip(NAMES, downloads):
        basis = json.loads(data)
        if basis["name"].lower() != name.lower():
            raise SystemExit(f"asked for {name}, received {basis['name']}")
        (folder / file_name(name)).write_bytes(data)
        digest = hashlib.sha256(data).hexdigest()[:16]
        rows.append(f"| {name} | `{file_name(name)}` | {basis['version']} | `{digest}` |")
        print(name, basis["version"], len(basis["elements"]), "elements", len(data), "bytes")

    today = datetime.date.today().isoformat()
    (folder / "README.md").write_text(
        "# Basis sets\n\n"
        "Elements H to Kr, as served by the [Basis Set Exchange](https://www.basissetexchange.org) "
        f"on {today}. The files are unchanged. Each one lists the papers to cite.\n\n"
        "Written by `rust/tools/reference/fetch_basis.py`; do not edit by hand.\n\n"
        "Cite the exchange as Pritchard et al., J. Chem. Inf. Model. 59, 4814 (2019), "
        "doi:10.1021/acs.jcim.9b00725.\n\n"
        "| Basis set | File | Revision | SHA-256 (first 16) |\n|---|---|---|---|\n"
        + "\n".join(rows)
        + "\n",
        encoding="utf-8",
        newline="\n",
    )


if __name__ == "__main__":
    main()
