#!/usr/bin/env python3
"""Validate and deterministically package the Agent2API CCode WASM provider.

Zero third-party dependencies. Safe to run with ``python -I`` from any current
working directory.
"""

from __future__ import annotations

import argparse
import hashlib
import io
import json
import os
import re
import stat
import sys
import tomllib
import zipfile
from pathlib import Path
from urllib.parse import urlsplit

EXPECTED_ID = "agent2api-wasm-ccode"
EXPECTED_PROVIDER = "ccode"
EXPECTED_TARGET = "wasm32-unknown-unknown"
EXPECTED_ENTRY = "ccode.wasm"
EXPECTED_ICONS = "assets"
EXPECTED_HOMEPAGE = "https://github.com/qoqxkaqoq/agent2api-wasm-ccode"
EXPECTED_LICENSE = "AGPL-3.0-only"
EXPECTED_ORIGIN = "https://api.ccode.si"
EXPECTED_ABI = 1
EXPECTED_MEMORY_MIB = 128
EXPECTED_CONCURRENCY = 4

REQUIRED_CAPABILITIES = (
    "http.v1",
    "resources.v1",
    "http.timeout.v1",
    "accounts.cas.v1",
    "accounts.identity.v1",
    "clock.v1",
    "catalog.v1",
    "chat.stream.v1",
    "login.forms.v1",
    "errors.v1",
)
FORBIDDEN_CAPABILITY_PREFIXES = (
    "desktop.",
    "settings.",
    "random.",
    "locks.",
    "state.",
)
ICON_EXTENSIONS = {".svg", ".png", ".webp", ".jpg", ".jpeg"}

MAX_ASSET_FILE_BYTES = 2 * 1024 * 1024
MAX_LICENSE_FILE_BYTES = 2 * 1024 * 1024
MAX_WASM_BYTES = 16 * 1024 * 1024
MAX_ZIP_BYTES = 24 * 1024 * 1024

ZIP_TIMESTAMP = (1980, 1, 1, 0, 0, 0)
WASM_MAGIC = b"\x00asm\x01\x00\x00\x00"
SHA256_RE = re.compile(r"^[0-9a-f]{64}$")
VERSION_RE = re.compile(r"^\d+\.\d+\.\d+(?:[-+][0-9A-Za-z.-]+)?$")
ID_RE = re.compile(r"^agent2api-wasm-[a-z0-9-]+$")
PROVIDER_RE = re.compile(r"^[a-z][a-z0-9-]*$")


class PackError(Exception):
    """A validation or packaging failure with a user-facing message."""


def require(condition: bool, message: str) -> None:
    if not condition:
        raise PackError(message)


def lstat_or_none(path: Path) -> os.stat_result | None:
    try:
        return path.lstat()
    except FileNotFoundError:
        return None


def ensure_regular_file(path: Path, label: str) -> os.stat_result:
    info = lstat_or_none(path)
    if info is None:
        raise PackError(f"missing {label}: {path}")
    if stat.S_ISLNK(info.st_mode):
        raise PackError(f"{label} must not be a symlink: {path}")
    if not stat.S_ISREG(info.st_mode):
        raise PackError(f"{label} is not a regular file: {path}")
    return info


def load_json(path: Path, label: str) -> dict:
    ensure_regular_file(path, label)
    try:
        data = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, UnicodeDecodeError, json.JSONDecodeError) as exc:
        raise PackError(f"invalid JSON in {label} ({path}): {exc}") from exc
    require(isinstance(data, dict), f"{label} must be a JSON object")
    return data


def validate_relative_path(value: object, label: str) -> str:
    require(isinstance(value, str) and bool(value), f"{label} must be a non-empty string")
    text = value
    require("\x00" not in text, f"{label} contains a NUL byte")
    require("\\" not in text, f"{label} must use forward slashes: {text!r}")
    require(":" not in text, f"{label} contains an illegal drive or stream separator: {text!r}")
    require(not text.startswith("/"), f"{label} must be relative: {text!r}")
    parts = text.split("/")
    require(
        all(part not in ("", ".", "..") for part in parts),
        f"{label} is empty, malformed, or escapes its root: {text!r}",
    )
    return text


def validate_archive_name(name: str) -> None:
    validate_relative_path(name, "archive entry")
    require(not name.endswith("/"), f"archive entry must be a file, not a directory: {name!r}")


def is_within(path: Path, root: Path) -> bool:
    try:
        path.resolve().relative_to(root.resolve())
        return True
    except ValueError:
        return False


def validate_pack(pack: dict, root: Path) -> None:
    require("ui" not in pack, "pack.json must not declare ui")
    require(
        type(pack.get("protocol")) is int and pack["protocol"] == 1,
        "pack.json protocol must be integer 1",
    )

    pack_id = pack.get("id")
    require(
        isinstance(pack_id, str) and ID_RE.fullmatch(pack_id) is not None,
        "pack.json id must match agent2api-wasm-[a-z0-9-]+",
    )
    require(pack_id == EXPECTED_ID, f"pack.json id must be {EXPECTED_ID!r}, got {pack_id!r}")

    name = pack.get("name")
    require(isinstance(name, str) and bool(name.strip()), "pack.json name must be non-empty")
    require(len(name) <= 128, "pack.json name is too long")
    require(not any(ord(ch) < 32 for ch in name), "pack.json name contains control characters")

    description = pack.get("description")
    require(
        isinstance(description, str) and bool(description.strip()),
        "pack.json description must be non-empty",
    )

    version = pack.get("version")
    require(
        isinstance(version, str) and VERSION_RE.fullmatch(version) is not None,
        "pack.json version must be a semantic version",
    )

    require(pack.get("license") == EXPECTED_LICENSE,
            f"pack.json license must be {EXPECTED_LICENSE!r}")

    providers = pack.get("providers")
    require(isinstance(providers, list) and len(providers) == 1,
            "pack.json providers must contain exactly one entry")
    provider = providers[0]
    require(isinstance(provider, dict), "pack.json provider entry must be an object")
    provider_id = provider.get("id")
    require(
        isinstance(provider_id, str) and PROVIDER_RE.fullmatch(provider_id) is not None,
        "pack.json provider id is invalid",
    )
    require(provider_id == EXPECTED_PROVIDER,
            f"pack.json provider id must be {EXPECTED_PROVIDER!r}, got {provider_id!r}")
    require(isinstance(provider.get("label"), str) and bool(provider["label"].strip()),
            "pack.json provider label must be non-empty")
    require(type(provider.get("order")) is int and provider["order"] >= 0,
            "pack.json provider order must be a non-negative integer")
    require(type(provider.get("default_enabled")) is bool,
            "pack.json provider default_enabled must be a boolean")

    entry = pack.get("entry")
    require(isinstance(entry, dict), "pack.json entry must be an object")
    require(set(entry) == {EXPECTED_TARGET},
            f"pack.json entry must only declare {EXPECTED_TARGET!r}")
    entry_name = entry[EXPECTED_TARGET]
    validate_relative_path(entry_name, "pack.json entry")
    require("/" not in entry_name, "pack.json entry must be a root-level .wasm filename")
    require(entry_name == EXPECTED_ENTRY,
            f"pack.json entry must be {EXPECTED_ENTRY!r}, got {entry_name!r}")

    icons = pack.get("icons")
    validate_relative_path(icons, "pack.json icons")
    require(icons == EXPECTED_ICONS, f"pack.json icons must be {EXPECTED_ICONS!r}")

    require(pack.get("homepage") == EXPECTED_HOMEPAGE,
            f"pack.json homepage must be {EXPECTED_HOMEPAGE!r}")

    require(not (root / "ui").exists(), "the package must not contain a ui/ directory")


def validate_cargo(root: Path, pack: dict) -> None:
    cargo_path = root / "Cargo.toml"
    ensure_regular_file(cargo_path, "Cargo.toml")
    try:
        with cargo_path.open("rb") as handle:
            cargo = tomllib.load(handle)
    except (OSError, UnicodeDecodeError, tomllib.TOMLDecodeError) as exc:
        raise PackError(f"invalid Cargo.toml: {exc}") from exc

    package = cargo.get("package")
    require(isinstance(package, dict), "Cargo.toml is missing [package]")
    require(package.get("name") == EXPECTED_ID,
            f"Cargo.toml package.name must be {EXPECTED_ID!r}")
    cargo_version = package.get("version")
    require(
        isinstance(cargo_version, str) and VERSION_RE.fullmatch(cargo_version) is not None,
        "Cargo.toml package.version must be a semantic version",
    )
    require(cargo_version == pack["version"],
            f"version mismatch: pack.json {pack['version']!r} != Cargo.toml {cargo_version!r}")
    if "license" in package:
        require(package["license"] == EXPECTED_LICENSE,
                f"Cargo.toml package.license must be {EXPECTED_LICENSE!r}")


def validate_wasm_manifest(wasm: dict) -> None:
    require(type(wasm.get("abi")) is int and wasm["abi"] == EXPECTED_ABI,
            f"wasm.json abi must be integer {EXPECTED_ABI}")
    require(wasm.get("verified") is False, "wasm.json verified must be false")

    memory = wasm.get("memory_mib")
    require(type(memory) is int and 8 <= memory <= 256,
            "wasm.json memory_mib must be an integer between 8 and 256")
    require(memory == EXPECTED_MEMORY_MIB,
            f"wasm.json memory_mib must be {EXPECTED_MEMORY_MIB}")

    concurrency = wasm.get("concurrency")
    require(type(concurrency) is int and 1 <= concurrency <= 64,
            "wasm.json concurrency must be a positive integer")
    require(concurrency == EXPECTED_CONCURRENCY,
            f"wasm.json concurrency must be {EXPECTED_CONCURRENCY}")

    origins = wasm.get("origins")
    require(isinstance(origins, list) and len(origins) == 1,
            f"wasm.json origins must contain only {EXPECTED_ORIGIN!r}")
    origin = origins[0]
    require(isinstance(origin, str) and origin == EXPECTED_ORIGIN,
            f"wasm.json origin must be exactly {EXPECTED_ORIGIN!r}")
    parsed = urlsplit(origin)
    require(parsed.scheme == "https", "wasm.json origin must use https")
    require(parsed.netloc == "api.ccode.si", "wasm.json origin host must be api.ccode.si")
    require(parsed.username is None and parsed.password is None,
            "wasm.json origin must not contain credentials")
    require(parsed.port is None, "wasm.json origin must not contain a port")
    require(parsed.path == "" and parsed.query == "" and parsed.fragment == "",
            "wasm.json origin must not contain a path, query, or fragment")
    require("*" not in origin, "wasm.json origin must not contain wildcards")

    requires = wasm.get("requires")
    require(isinstance(requires, list) and bool(requires),
            "wasm.json requires must be a non-empty array")
    require(all(isinstance(item, str) and bool(item) for item in requires),
            "wasm.json requires must contain non-empty strings")
    require(len(requires) == len(set(requires)), "wasm.json requires contains duplicates")

    forbidden = [item for item in requires if item.startswith(FORBIDDEN_CAPABILITY_PREFIXES)]
    require(not forbidden,
            "wasm.json requires forbidden desktop/state capabilities: " + ", ".join(forbidden))
    unknown = [item for item in requires if item not in REQUIRED_CAPABILITIES]
    require(not unknown,
            "wasm.json requires unknown or extra capabilities: " + ", ".join(unknown))
    missing = [item for item in REQUIRED_CAPABILITIES if item not in requires]
    require(not missing,
            "wasm.json is missing required capabilities: " + ", ".join(missing))

    helpers = wasm.get("helpers")
    require(not helpers, "wasm.json must not declare native helpers")


def collect_tree(
    root: Path,
    relative_dir: str,
    label: str,
    max_file_bytes: int,
) -> list[tuple[str, bytes]]:
    base = root / relative_dir
    info = lstat_or_none(base)
    if info is None:
        raise PackError(f"missing {label} directory: {base}")
    if stat.S_ISLNK(info.st_mode):
        raise PackError(f"{label} directory must not be a symlink: {base}")
    if not stat.S_ISDIR(info.st_mode):
        raise PackError(f"{label} path is not a directory: {base}")
    require(is_within(base, root), f"{label} directory escapes the repository root: {base}")

    entries: list[tuple[str, bytes]] = []

    def walk(current: Path, rel_parts: list[str]) -> None:
        try:
            children = sorted(os.scandir(current), key=lambda item: item.name)
        except OSError as exc:
            raise PackError(f"cannot read {label} directory {current}: {exc}") from exc
        for child in children:
            name = child.name
            require(name not in ("", ".", ".."), f"illegal {label} entry name: {name!r}")
            require("\x00" not in name and "\\" not in name and ":" not in name,
                    f"illegal {label} entry name: {name!r}")
            child_path = Path(child.path)
            child_info = lstat_or_none(child_path)
            if child_info is None:
                raise PackError(f"{label} entry disappeared: {child_path}")
            rel = "/".join(rel_parts + [name])
            if stat.S_ISLNK(child_info.st_mode):
                raise PackError(f"{label} must not contain symlinks: {rel}")
            if stat.S_ISDIR(child_info.st_mode):
                walk(child_path, rel_parts + [name])
            elif stat.S_ISREG(child_info.st_mode):
                size = child_info.st_size
                require(size > 0, f"{label} file is empty: {rel}")
                require(
                    size <= max_file_bytes,
                    f"{label} file exceeds {max_file_bytes // (1024 * 1024)} MiB: {rel} ({size} bytes)",
                )
                data = child_path.read_bytes()
                require(len(data) == size, f"short read from {label} file: {rel}")
                entries.append((f"{relative_dir}/{rel}", data))
            else:
                raise PackError(f"unsupported file type in {label}: {rel}")

    walk(base, [])
    require(entries, f"{label} directory is empty: {base}")
    return entries


def collect_assets(root: Path, icons_dir: str) -> list[tuple[str, bytes]]:
    entries = collect_tree(root, icons_dir, "assets", MAX_ASSET_FILE_BYTES)
    names = {name for name, _ in entries}
    require("assets/ccode.svg" in names, "assets/ccode.svg is missing")
    has_icon = any(Path(name).suffix.lower() in ICON_EXTENSIONS for name, _ in entries)
    require(has_icon, "assets directory contains no supported icon image")
    return entries


def collect_licenses(root: Path) -> list[tuple[str, bytes]]:
    entries = collect_tree(root, "licenses", "licenses", MAX_LICENSE_FILE_BYTES)
    names = {name for name, _ in entries}
    require("licenses/Apache-2.0" in names, "licenses/Apache-2.0 is missing")
    apache = next(data for name, data in entries if name == "licenses/Apache-2.0")
    apache_text = apache.decode("utf-8", errors="replace")
    require("Apache License" in apache_text and "Version 2.0" in apache_text,
            "licenses/Apache-2.0 must contain the Apache License 2.0 text")
    return entries


def collect_root_docs(root: Path) -> list[tuple[str, bytes]]:
    entries: list[tuple[str, bytes]] = []
    for name in ("LICENSE", "NOTICE"):
        path = root / name
        ensure_regular_file(path, name)
        data = path.read_bytes()
        require(data, f"{name} is empty")
        entries.append((name, data))

    license_text = dict(entries)["LICENSE"].decode("utf-8", errors="replace")
    require("GNU AFFERO GENERAL PUBLIC LICENSE" in license_text and "Version 3" in license_text,
            "LICENSE must contain the GNU AGPL v3 text")
    notice_text = dict(entries)["NOTICE"].decode("utf-8", errors="replace")
    require("https://github.com/aqiu817/magpie-ccode" in notice_text,
            "NOTICE must retain the original project attribution")
    require("Apache-2.0" in notice_text, "NOTICE must record the original Apache-2.0 license")
    require("AGPL-3.0-only" in notice_text, "NOTICE must record AGPL-3.0-only")
    require("06f39dd8b81ffddc7bb4892c68c6e7eda00cdd4e" in notice_text,
            "NOTICE must pin the Agent2Providers SDK revision")
    return entries


def validate_wasm_file(path: Path) -> bytes:
    info = ensure_regular_file(path, "wasm binary")
    size = info.st_size
    require(size > 0, f"wasm binary is empty: {path}")
    require(size <= MAX_WASM_BYTES, f"wasm binary exceeds 16 MiB: {path} ({size} bytes)")
    data = path.read_bytes()
    require(len(data) == size, f"short read from wasm binary: {path}")
    require(data[:8] == WASM_MAGIC,
            f"wasm binary has invalid magic/version (expected 00 61 73 6d 01 00 00 00): {path}")
    return data


def canonical_json_bytes(value: object) -> bytes:
    return (json.dumps(value, ensure_ascii=False, indent=2) + "\n").encode("utf-8")


def build_zip(entries: list[tuple[str, bytes]]) -> bytes:
    seen: set[str] = set()
    for name, _ in entries:
        validate_archive_name(name)
        require(name not in seen, f"duplicate archive entry: {name}")
        seen.add(name)

    buffer = io.BytesIO()
    with zipfile.ZipFile(buffer, "w", compression=zipfile.ZIP_DEFLATED, compresslevel=9) as archive:
        for name, data in sorted(entries, key=lambda item: item[0]):
            info = zipfile.ZipInfo(filename=name, date_time=ZIP_TIMESTAMP)
            info.compress_type = zipfile.ZIP_DEFLATED
            info.create_system = 3
            info.external_attr = (stat.S_IFREG | 0o644) << 16
            info.flag_bits |= 0x800
            info.extra = b""
            info.comment = b""
            archive.writestr(info, data, compress_type=zipfile.ZIP_DEFLATED, compresslevel=9)
    return buffer.getvalue()


def validate_zip_bytes(data: bytes, entry_name: str) -> None:
    require(len(data) <= MAX_ZIP_BYTES, f"ZIP exceeds 24 MiB: {len(data)} bytes")
    required_root = {"pack.json", "wasm.json", entry_name, "LICENSE", "NOTICE"}
    try:
        archive = zipfile.ZipFile(io.BytesIO(data), "r")
    except zipfile.BadZipFile as exc:
        raise PackError(f"generated ZIP is invalid: {exc}") from exc
    with archive:
        infos = archive.infolist()
        names = [info.filename for info in infos]
        require(len(names) == len(set(names)), "ZIP contains duplicate entries")
        require(all(not name.endswith("/") for name in names),
                "ZIP must contain files only, without directory entries")
        missing = required_root - set(names)
        require(not missing, "ZIP root is missing: " + ", ".join(sorted(missing)))
        for name in names:
            validate_archive_name(name)
            if "/" in name:
                top = name.split("/", 1)[0]
                require(top in ("assets", "licenses"), f"unexpected directory in ZIP: {name}")
            else:
                require(name in required_root, f"unexpected root entry in ZIP: {name}")
        require(any(name.startswith("assets/") for name in names), "ZIP is missing assets/**")
        require("licenses/Apache-2.0" in names, "ZIP is missing licenses/Apache-2.0")
        require(archive.testzip() is None, "ZIP integrity check failed")


def write_outputs(output_dir: Path, zip_name: str, zip_bytes: bytes) -> tuple[Path, Path]:
    try:
        output_dir.mkdir(parents=True, exist_ok=True)
    except OSError as exc:
        raise PackError(f"cannot create output directory {output_dir}: {exc}") from exc
    require(output_dir.is_dir(), f"output path is not a directory: {output_dir}")

    digest = hashlib.sha256(zip_bytes).hexdigest()
    require(SHA256_RE.fullmatch(digest) is not None, "internal error: invalid SHA-256 digest")
    sha_text = f"{digest}  {zip_name}\n"
    require(re.fullmatch(r"[0-9a-f]{64}  [^\r\n]+\n", sha_text) is not None,
            "internal error: invalid .sha256 format")

    zip_path = output_dir / zip_name
    sha_path = output_dir / f"{zip_name}.sha256"
    zip_path.write_bytes(zip_bytes)
    sha_path.write_text(sha_text, encoding="ascii", newline="\n")
    written = sha_path.read_text(encoding="ascii")
    require(written == sha_text, "failed to write the .sha256 file in the expected format")
    return zip_path, sha_path


def default_root() -> Path:
    return Path(__file__).resolve().parent.parent


def parse_args(argv: list[str]) -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description="Validate and deterministically package the Agent2API CCode WASM provider.",
    )
    parser.add_argument(
        "--validate-only",
        action="store_true",
        help="validate manifests, assets, licenses, and (if present) the wasm binary without creating a ZIP",
    )
    parser.add_argument(
        "--wasm",
        metavar="PATH",
        help="path to the built wasm binary (default: <repo>/target/wasm32-unknown-unknown/release/agent2api_wasm_ccode.wasm)",
    )
    parser.add_argument(
        "--output-dir",
        "--out",
        dest="output_dir",
        metavar="DIR",
        help="directory for the ZIP and .sha256 (default: <repo>/dist)",
    )
    parser.add_argument(
        "--root",
        metavar="DIR",
        help="repository root (default: parent directory of scripts/)",
    )
    return parser.parse_args(argv)


def resolve_cli_path(value: str) -> Path:
    path = Path(value).expanduser()
    if not path.is_absolute():
        path = Path.cwd() / path
    return path.resolve()


def main(argv: list[str] | None = None) -> int:
    args = parse_args(sys.argv[1:] if argv is None else argv)
    root = resolve_cli_path(args.root) if args.root else default_root()
    try:
        require(root.is_dir(), f"repository root is not a directory: {root}")

        pack_path = root / "pack.json"
        wasm_manifest_path = root / "wasm.json"
        pack = load_json(pack_path, "pack.json")
        wasm_manifest = load_json(wasm_manifest_path, "wasm.json")
        validate_pack(pack, root)
        validate_cargo(root, pack)
        validate_wasm_manifest(wasm_manifest)

        assets = collect_assets(root, pack["icons"])
        licenses = collect_licenses(root)
        root_docs = collect_root_docs(root)

        default_wasm_path = root / "target" / EXPECTED_TARGET / "release" / "agent2api_wasm_ccode.wasm"
        explicit_wasm = args.wasm is not None
        wasm_path = resolve_cli_path(args.wasm) if explicit_wasm else default_wasm_path

        wasm_bytes: bytes | None = None
        if args.validate_only:
            if explicit_wasm or wasm_path.exists() or wasm_path.is_symlink():
                wasm_bytes = validate_wasm_file(wasm_path)
            print(f"validate-only: OK ({pack['id']} {pack['version']})")
            print(f"  pack.json: {pack_path}")
            print(f"  wasm.json: {wasm_manifest_path}")
            print(f"  assets: {len(assets)} file(s)")
            print(f"  licenses: {len(licenses)} file(s)")
            if wasm_bytes is None:
                print(f"  wasm: skipped (not built): {wasm_path}")
            else:
                print(f"  wasm: {len(wasm_bytes)} bytes, magic OK ({wasm_path})")
            return 0

        wasm_bytes = validate_wasm_file(wasm_path)
        entry_name = pack["entry"][EXPECTED_TARGET]
        entries: list[tuple[str, bytes]] = [
            ("pack.json", canonical_json_bytes({k: v for k, v in pack.items() if k != "signature"})),
            ("wasm.json", canonical_json_bytes(wasm_manifest)),
            (entry_name, wasm_bytes),
            *root_docs,
            *assets,
            *licenses,
        ]
        zip_bytes = build_zip(entries)
        validate_zip_bytes(zip_bytes, entry_name)

        output_dir = resolve_cli_path(args.output_dir) if args.output_dir else root / "dist"
        zip_name = f"{pack['id']}-{pack['version']}-{EXPECTED_TARGET}.zip"
        zip_path, sha_path = write_outputs(output_dir, zip_name, zip_bytes)
        print(f"packed: {zip_path} ({len(zip_bytes)} bytes)")
        print(f"sha256: {sha_path}")
        return 0
    except PackError as exc:
        print(f"pack.py: error: {exc}", file=sys.stderr)
        return 2
    except OSError as exc:
        print(f"pack.py: error: {exc}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
