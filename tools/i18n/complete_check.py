"""Fail when a catalog lacks rows that i18n/en.tsv has (a release gate).

    python tools/i18n/complete_check.py [--i18n-dir <dir>]

A row is the pair (context, English text) of a non-comment line. Blank translations and empty
plural forms count as missing, as does a whole catalog absent for a language in languages.tsv.
The release workflow runs this before anything is built: a release must not ship texts that show
in English in another language. Fill in blank reviewed translations by hand, then run
`python tools/i18n/translate.py --all` on main and commit its catalogs (see RELEASING.md).
Pull requests are not gated: they only add English.
Prints the missing rows per language (at most 5 each) and exits 1 when any catalog lacks one.
"""

import argparse
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
NOT_CATALOGS = {"en.tsv", "languages.tsv"}


def rows(path, *, translated=False):
    """The (context, source) pairs of a catalog, in file order."""
    out = []
    for line in path.read_text(encoding="utf-8").splitlines():
        if line.startswith("#") or not line.strip():
            continue
        cols = line.split("\t")
        if len(cols) != 3:
            continue
        context, source, text = cols
        if translated:
            forms = text.split("|") if context in ("@plural", "@msgplural") else [text]
            if any(not form.strip() for form in forms):
                continue
        out.append((context, source))
    return out


def missing(i18n):
    """{language code: [(context, source), ...]} of every catalog's missing rows."""
    wanted = rows(i18n / "en.tsv")
    result = {}
    catalogs = {p.stem: p for p in i18n.glob("*.tsv") if p.name not in NOT_CATALOGS}
    registry = i18n / "languages.tsv"
    lines = registry.read_text(encoding="utf-8").splitlines() if registry.is_file() else []
    listed = {line.split("\t", 1)[0] for line in lines if line.strip() and not line.startswith("#")}
    for code in sorted((catalogs.keys() | listed) - {"en"}):
        have = set(rows(catalogs[code], translated=True)) if code in catalogs else set()
        lacks = [r for r in wanted if r not in have]
        if lacks:
            result[code] = lacks
    return result


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--i18n-dir", default=str(ROOT / "i18n"))
    args = ap.parse_args()
    result = missing(Path(args.i18n_dir))
    for code, lacks in result.items():
        print(f"{code}: {len(lacks)} row(s) missing, e.g.")
        for context, source in lacks[:5]:
            print(f"    {context} | {source[:70]}")
    if result:
        print(f"{len(result)} catalog(s) lack rows of en.tsv: fill in any blank reviewed rows, then run "
              "`python tools/i18n/translate.py --all` on main and commit the catalogs "
              "(RELEASING.md).")
        return 1
    print("every catalog has every row of en.tsv")
    return 0


if __name__ == "__main__":
    sys.exit(main())
