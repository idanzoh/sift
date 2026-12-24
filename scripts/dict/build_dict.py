#!/usr/bin/env python3
"""Build the offline dictionary packs used by Sift's dictionary provider.

Two inputs are supported:

1. WordNet 3.1 (Princeton, permissive WordNet license) — required for the base pack.
   The script downloads `wn3.1.dict.tar.gz` on first use if `--wordnet-dir` is not given and
   extracts it into a cache directory. It emits a compact gzipped TSV:

       word <TAB> pos <TAB> gloss <TAB> synonyms <TAB> antonyms

   The committed mini pack (`crates/sift-providers/data/dict/wn-mini.tsv.gz`) is built with
   `--limit 22000` (the most frequent WordNet lemmas by sense count); `--limit 0` emits all
   ~146k words (a few MB gzipped) for a local full pack under `%APPDATA%\\Sift\\dict\\`.

2. Wiktionary English extract (kaikki.org machine-readable JSONL, CC BY-SA 4.0) — optional.
   Pass `--wiktionary path/to/kaikki.org-dictionary-English.jsonl` to emit `wiktionary-en.tsv`
   (word, pos, ipa, definition, examples, synonyms). It is not committed to keep the repository
   light; place the produced TSV in `%APPDATA%\\Sift\\dict\\wiktionary-en.tsv` and the
   provider loads it automatically (richer senses, IPA pronunciation, source attribution).

Usage examples:

    python scripts/dict/build_dict.py
    python scripts/dict/build_dict.py --limit 0 --out "%APPDATA%/Sift/dict/wn-en.tsv.gz"
    python scripts/dict/build_dict.py --wiktionary kaikki-en.jsonl \\
        --out-wiktionary "%APPDATA%/Sift/dict/wiktionary-en.tsv"

Attribution/licensing: see crates/sift-providers/data/dict/NOTICE.md.
"""

from __future__ import annotations

import argparse
import collections
import gzip
import io
import os
import sys
import tarfile
import time
import urllib.request

WORDNET_URL = "https://wordnetcode.princeton.edu/wn3.1.dict.tar.gz"
POS_MAP = {"n": "n", "v": "v", "a": "adj", "s": "adj", "r": "adv"}
POS_ORDER = {"n": 0, "v": 1, "adj": 2, "adv": 3}
DEFAULT_OUT = os.path.join(
    os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__)))),
    "crates",
    "sift-providers",
    "data",
    "dict",
    "wn-mini.tsv.gz",
)


def ensure_wordnet(wordnet_dir: str | None, cache_dir: str) -> str:
    if wordnet_dir:
        if not os.path.isdir(wordnet_dir):
            sys.exit(f"WordNet directory not found: {wordnet_dir}")
        # Accept either the extracted 'dict' folder or its parent.
        if os.path.isdir(os.path.join(wordnet_dir, "dict")):
            return os.path.join(wordnet_dir, "dict")
        return wordnet_dir
    os.makedirs(cache_dir, exist_ok=True)
    dict_dir = os.path.join(cache_dir, "dict")
    if os.path.isdir(dict_dir) and os.path.exists(os.path.join(dict_dir, "data.noun")):
        return dict_dir
    archive = os.path.join(cache_dir, "wn3.1.dict.tar.gz")
    if not os.path.exists(archive):
        print(f"downloading {WORDNET_URL} -> {archive}")
        urllib.request.urlretrieve(WORDNET_URL, archive)
    with tarfile.open(archive, "r:gz") as tar:
        tar.extractall(cache_dir)
    return dict_dir


def parse_index(dict_dir: str, filename: str):
    # word -> (tagsense_cnt, [synset offsets in sense order])
    result = {}
    path = os.path.join(dict_dir, filename)
    with open(path, encoding="latin-1") as handle:
        for line in handle:
            if not line or line[0] == " ":
                continue
            parts = line.split()
            if len(parts) < 7:
                continue
            word = parts[0].replace("_", " ")
            pos = parts[1]
            try:
                p_cnt = int(parts[3])
                tag_cnt = int(parts[5 + p_cnt])
            except (ValueError, IndexError):
                continue
            offsets = parts[6 + p_cnt:]
            if word.lower() in result:
                # Duplicate lemmas across adjective/adjective-satellite entries: keep first.
                continue
            result[(word.lower(), pos)] = (tag_cnt, offsets)
    return result


def parse_data(dict_dir: str, filename: str):
    path = os.path.join(dict_dir, filename)
    by_offset = {}
    with open(path, encoding="latin-1") as handle:
        for line in handle:
            if not line or line[0] == " ":
                continue
            bar = line.find(" | ")
            if bar < 0:
                continue
            head, gloss = line[:bar], line[bar + 3:].strip()
            toks = head.split()
            try:
                offset = toks[0]
                ss_type = toks[2]
                w_cnt = int(toks[3])
            except (ValueError, IndexError):
                continue
            words = []
            i = 4
            for _ in range(w_cnt):
                if i >= len(toks):
                    break
                raw = toks[i]
                i += 2
                raw = raw.replace("_", " ")
                if raw.endswith("(a)") or raw.endswith("(p)") or raw.endswith("(ip)"):
                    raw = raw[: raw.rfind("(")]
                if raw:
                    words.append(raw)
            try:
                ptr_cnt = int(toks[i])
                i += 1
            except (ValueError, IndexError):
                ptr_cnt = 0
            ptrs = []
            for _ in range(ptr_cnt):
                if i + 2 < len(toks):
                    ptrs.append((toks[i], toks[i + 1]))
                i += 4
            pos = POS_MAP.get(ss_type, ss_type)
            by_offset[offset] = {"words": words, "gloss": gloss, "ptrs": ptrs, "pos": pos}
    return by_offset


def parse_cntlist(dict_dir: str) -> collections.Counter:
    counts: collections.Counter = collections.Counter()
    path = os.path.join(dict_dir, "cntlist")
    if not os.path.exists(path):
        path = os.path.join(dict_dir, "cntlist.rev")
    if not os.path.exists(path):
        return counts
    with open(path, encoding="latin-1") as handle:
        for line in handle:
            parts = line.split()
            if len(parts) >= 2 and "%" in parts[1] and parts[0].isdigit():
                # cntlist: <count> <sense_key> <sense_number>
                count = int(parts[0])
                key = parts[1]
            elif len(parts) >= 3 and "%" in parts[0]:
                # cntlist.rev: <sense_key> <offset> <sense_number> <count>
                key = parts[0]
                try:
                    count = int(parts[-1])
                except ValueError:
                    continue
            else:
                continue
            word = key.split("%")[0].replace("_", " ").lower()
            counts[word] += count
    return counts


def build_wordnet(wordnet_dir: str, limit: int, out_path: str) -> None:
    started = time.time()
    index = {}
    for name in ("index.noun", "index.verb", "index.adj", "index.adv"):
        index.update(parse_index(wordnet_dir, name))
    synsets = {}
    for name in ("data.noun", "data.verb", "data.adj", "data.adv"):
        synsets.update(parse_data(wordnet_dir, name))
    counts = parse_cntlist(wordnet_dir)

    entries: dict[str, list[dict]] = collections.defaultdict(list)
    seen = set()
    for (word, pos), (tag_cnt, offsets) in index.items():
        if not word or len(word) > 48 or not word.strip():
            continue
        for rank, offset in enumerate(offsets):
            syn = synsets.get(offset)
            if not syn:
                continue
            synonyms = [w for w in syn["words"] if w.lower() != word]
            antonyms = []
            for sym, target_offset in syn["ptrs"]:
                if sym == "!":
                    target = synsets.get(target_offset)
                    if target:
                        antonyms.extend(w for w in target["words"] if w.lower() != word)
            dedup_key = (word, pos, syn["gloss"])
            if dedup_key in seen:
                continue
            seen.add(dedup_key)
            entries[word].append(
                {
                    "pos": pos,
                    "rank": rank,
                    "tag": tag_cnt,
                    "gloss": syn["gloss"],
                    "syn": synonyms[:10],
                    "ant": antonyms[:6],
                }
            )
    for word in entries:
        entries[word].sort(key=lambda e: (POS_ORDER.get(e["pos"], 9), e["rank"]))

    def sort_key(word: str):
        score = counts.get(word, 0) * 1000 + sum(e["tag"] for e in entries[word][:4])
        return (-score, word)

    words = sorted(entries.keys(), key=sort_key)
    if limit and limit > 0:
        words = words[:limit]

    buffer = io.StringIO()
    sense_limit = 8

    def pick_senses(senses):
        groups = collections.OrderedDict()
        for sense in sorted(senses, key=lambda e: POS_ORDER.get(e["pos"], 9)):
            groups.setdefault(sense["pos"], []).append(sense)
        ordered = []
        depth = max((len(group) for group in groups.values()), default=0)
        for rank in range(depth):
            for group in groups.values():
                if rank < len(group) and len(ordered) < sense_limit:
                    ordered.append(group[rank])
        return ordered

    selected_counts = []
    for word in words:
        chosen = pick_senses(entries[word])
        selected_counts.append(len(chosen))
        for sense in chosen:
            gloss = sense["gloss"].replace("\t", " ").replace("\n", " ").strip()
            syn = "; ".join(s for s in sense["syn"] if s and "\t" not in s)
            ant = "; ".join(a for a in sense["ant"] if a and "\t" not in a)
            buffer.write(f"{word}\t{sense['pos']}\t{gloss}\t{syn}\t{ant}\n")
    payload = buffer.getvalue().encode("utf-8")
    os.makedirs(os.path.dirname(os.path.abspath(out_path)), exist_ok=True)
    if out_path.endswith(".gz"):
        with gzip.open(out_path, "wb", compresslevel=9) as handle:
            handle.write(payload)
    else:
        with open(out_path, "wb") as handle:
            handle.write(payload)
    print(
        f"wrote {len(words)} words / {sum(selected_counts)} senses "
        f"({len(payload)} bytes raw -> {os.path.getsize(out_path)} bytes) to {out_path} in {time.time() - started:.1f}s"
    )


def build_wiktionary(jsonl_path: str, out_path: str, limit: int = 0) -> None:
    """Convert a kaikki.org English JSONL extract into a compact TSV for the runtime."""
    started = time.time()
    count = 0
    os.makedirs(os.path.dirname(os.path.abspath(out_path)), exist_ok=True)
    with open(jsonl_path, encoding="utf-8") as src, open(out_path, "w", encoding="utf-8", newline="\n") as dst:
        for line in src:
            try:
                import json

                item = json.loads(line)
            except Exception:
                continue
            if item.get("lang_code") not in (None, "en") and item.get("lang") not in (None, "English"):
                continue
            word = (item.get("word") or "").strip().lower()
            if not word or len(word) > 64 or any(ch in word for ch in "\t\n"):
                continue
            pos = (item.get("pos") or "").replace("\t", " ")
            ipa = ""
            for sound in item.get("sounds") or []:
                if sound.get("ipa"):
                    ipa = sound["ipa"].replace("\t", " ").replace("\n", " ")
                    break
            definitions = []
            examples = []
            for sense in item.get("senses") or []:
                for gloss in sense.get("glosses") or []:
                    gloss = " ".join(str(gloss).split())
                    if gloss and "\t" not in gloss:
                        definitions.append(gloss)
                for example in sense.get("examples") or []:
                    if isinstance(example, dict):
                        text = example.get("text") or example.get("example")
                    else:
                        text = str(example)
                    if text:
                        text = " ".join(str(text).split())
                        if text and "\t" not in text:
                            examples.append(text)
            if not definitions:
                continue
            synonyms = []
            for syn in item.get("synonyms") or []:
                value = syn.get("word") if isinstance(syn, dict) else syn
                if value:
                    synonyms.append(str(value).replace("\t", " "))
            dst.write(
                "\t".join(
                    [
                        word,
                        pos,
                        ipa,
                        " | ".join(definitions[:8]),
                        " | ".join(examples[:3]),
                        "; ".join(synonyms[:10]),
                    ]
                )
                + "\n"
            )
            count += 1
            if limit and count >= limit:
                break
    print(f"wrote {count} Wiktionary entries ({os.path.getsize(out_path)} bytes) to {out_path} in {time.time() - started:.1f}s")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--wordnet-dir", help="extracted WordNet 3.1 dict directory (default: download+cache)")
    parser.add_argument("--cache-dir", default=os.path.join(os.path.expanduser("~"), ".cache", "sift-dict"))
    parser.add_argument("--limit", type=int, default=22000, help="number of WordNet lemmas (0 = all)")
    parser.add_argument("--out", default=DEFAULT_OUT, help="output WordNet TSV(.gz) path")
    parser.add_argument("--wiktionary", help="optional kaikki.org English JSONL path")
    parser.add_argument("--out-wiktionary", default="wiktionary-en.tsv", help="output Wiktionary TSV path")
    parser.add_argument("--wiktionary-limit", type=int, default=0)
    parser.add_argument("--skip-wordnet", action="store_true")
    args = parser.parse_args()

    if not args.skip_wordnet:
        dict_dir = ensure_wordnet(args.wordnet_dir, args.cache_dir)
        build_wordnet(dict_dir, args.limit, args.out)
    if args.wiktionary:
        build_wiktionary(args.wiktionary, args.out_wiktionary, args.wiktionary_limit)


if __name__ == "__main__":
    main()
