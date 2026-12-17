#!/usr/bin/env python3
"""Homelab migration, snapshot backup, verification & safe restore CLI for Open Anime Assistant.

Captures:
- conf.yaml (and conf.yaml.backup, .resource_modules.json if present)
- .llm_provider_secret.key (AES-256-GCM provider secret key)
- SQLite stores via online sqlite3.backup() (safe even while server is running):
    * .llm_providers.sqlite3
    * .tts_providers.sqlite3
    * .mcp_servers.sqlite3
    * generated_files/.assistant_knowledge.sqlite3 (Brain memories & Skills)
    * generated_files/.workspaces.sqlite3
- chat_history/, characters/, and generated_files/ workspace files

Usage:
    uv run python scripts/backup_restore.py backup [--root .] [--out backups/hana_snapshot.tar.gz]
    uv run python scripts/backup_restore.py verify backups/hana_snapshot.tar.gz
    uv run python scripts/backup_restore.py restore backups/hana_snapshot.tar.gz [--target .] [--force]
"""

from __future__ import annotations

import argparse
from datetime import datetime, timezone
import hashlib
import io
import json
import os
from pathlib import Path, PurePosixPath
import sqlite3
import sys
import tarfile
import tempfile
from typing import Any

MANIFEST_NAME = "manifest.json"
FORMAT_VERSION = 1
MAX_MEMBER_BYTES = 256 * 1024 * 1024  # 256 MB per file safety cap
MAX_TOTAL_BYTES = 2 * 1024 * 1024 * 1024  # 2 GB total archive safety cap

ROOT_FILES = (
    "conf.yaml",
    "conf.yaml.backup",
    "data/resource_modules.json",
    ".resource_modules.json",
    ".custom_commands.json",
    ".llm_provider_secret.key",
)

ROOT_SQLITE_DBS = (
    ".llm_providers.sqlite3",
    ".tts_providers.sqlite3",
    ".mcp_servers.sqlite3",
)

NESTED_SQLITE_DBS = (
    "generated_files/.assistant_knowledge.sqlite3",
    "generated_files/.workspaces.sqlite3",
)

BACKUP_DIRS = (
    "characters",
    "chat_history",
    "generated_files",
)

SENSITIVE_SUFFIXES = (".sqlite3", ".key")
SENSITIVE_NAMES = {
    "conf.yaml",
    "conf.yaml.backup",
    ".custom_commands.json",
    ".llm_provider_secret.key",
}


class BackupRestoreError(RuntimeError):
    """Raised when backup validation or safe extraction fails."""


def _is_sensitive_relpath(rel_posix: str) -> bool:
    name = PurePosixPath(rel_posix).name
    return name in SENSITIVE_NAMES or any(name.endswith(sfx) for sfx in SENSITIVE_SUFFIXES)


def _set_owner_only(path: Path) -> None:
    try:
        os.chmod(path, 0o600)
    except OSError:
        pass


def _sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def _sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as fh:
        while chunk := fh.read(65536):
            h.update(chunk)
    return h.hexdigest()


def _snapshot_sqlite_bytes(db_path: Path) -> bytes:
    """Use SQLite's online backup API to produce a consistent single-file snapshot."""
    with tempfile.TemporaryDirectory() as tmp_dir:
        snap_path = Path(tmp_dir) / "snapshot.sqlite3"
        src_conn = sqlite3.connect(f"file:{db_path}?mode=ro", uri=True)
        try:
            dst_conn = sqlite3.connect(snap_path)
            try:
                src_conn.backup(dst_conn)
            finally:
                dst_conn.close()
        finally:
            src_conn.close()
        return snap_path.read_bytes()


def _validate_archive_member_path(name: str) -> str:
    """Reject absolute paths, parent traversal ('..'), backslashes, and empty names."""
    if not name or "\\" in name or name.startswith("/"):
        raise BackupRestoreError(f"Unsafe archive member path rejected: {name!r}")
    pure = PurePosixPath(name)
    parts = pure.parts
    if not parts or any(p in ("", ".", "..") for p in parts):
        raise BackupRestoreError(f"Path traversal in archive member rejected: {name!r}")
    return pure.as_posix()


def create_backup(
    root_dir: str | Path = ".",
    out_path: str | Path | None = None,
    *,
    include_workspaces: bool = True,
) -> dict[str, Any]:
    """Create a checksummed .tar.gz snapshot of configuration, secrets, SQLite DBs, and memory."""
    root = Path(root_dir).resolve()
    if not root.is_dir():
        raise BackupRestoreError(f"Source root directory does not exist: {root}")

    if out_path is None:
        stamp = datetime.now(timezone.utc).strftime("%Y%m%d_%H%M%S")
        target_archive = root / "backups" / f"hana_backup_{stamp}.tar.gz"
    else:
        target_archive = Path(out_path).resolve()

    target_archive.parent.mkdir(parents=True, exist_ok=True)

    manifest_files: dict[str, dict[str, Any]] = {}
    sqlite_rel_set = set(ROOT_SQLITE_DBS) | set(NESTED_SQLITE_DBS)

    tmp_fd, tmp_archive_str = tempfile.mkstemp(
        prefix=".hana_backup_", suffix=".tar.gz", dir=str(target_archive.parent)
    )
    os.close(tmp_fd)
    tmp_archive = Path(tmp_archive_str)
    _set_owner_only(tmp_archive)

    try:
        with tarfile.open(tmp_archive, mode="w:gz") as tf:
            def _add_bytes(rel_posix: str, payload: bytes) -> None:
                info = tarfile.TarInfo(name=rel_posix)
                info.size = len(payload)
                info.mtime = int(datetime.now(timezone.utc).timestamp())
                info.mode = 0o600 if _is_sensitive_relpath(rel_posix) else 0o644
                tf.addfile(info, io.BytesIO(payload))
                manifest_files[rel_posix] = {
                    "sha256": _sha256_bytes(payload),
                    "size": len(payload),
                    "sensitive": _is_sensitive_relpath(rel_posix),
                }

            def _add_regular_file(rel_posix: str, fs_path: Path) -> None:
                if fs_path.is_symlink() or not fs_path.is_file():
                    return
                size = fs_path.stat().st_size
                if size > MAX_MEMBER_BYTES:
                    return
                digest = _sha256_file(fs_path)
                info = tarfile.TarInfo(name=rel_posix)
                info.size = size
                info.mtime = int(fs_path.stat().st_mtime)
                info.mode = 0o600 if _is_sensitive_relpath(rel_posix) else 0o644
                with fs_path.open("rb") as fh:
                    tf.addfile(info, fh)
                manifest_files[rel_posix] = {
                    "sha256": digest,
                    "size": size,
                    "sensitive": _is_sensitive_relpath(rel_posix),
                }

            # 1. Root config & secret files
            for fname in ROOT_FILES:
                fpath = root / fname
                if fpath.is_file() and not fpath.is_symlink():
                    _add_regular_file(fname, fpath)

            # 2. Online SQLite snapshots (root & nested)
            for db_rel in sorted(sqlite_rel_set):
                db_file = root / db_rel
                if db_file.is_file() and not db_file.is_symlink():
                    snap_bytes = _snapshot_sqlite_bytes(db_file)
                    _add_bytes(db_rel, snap_bytes)

            # 3. Data directories (characters, chat_history, generated_files)
            for dname in BACKUP_DIRS:
                if dname == "generated_files" and not include_workspaces:
                    continue
                dpath = root / dname
                if not dpath.is_dir() or dpath.is_symlink():
                    continue
                for dirpath, dirnames, filenames in os.walk(dpath, followlinks=False):
                    dirnames[:] = sorted(
                        d for d in dirnames if d != "__pycache__" and not (Path(dirpath) / d).is_symlink()
                    )
                    for fn in sorted(filenames):
                        # Skip SQLite WAL/SHM & DBs already captured via online .backup()
                        if fn.endswith((".sqlite3-wal", ".sqlite3-shm", ".sqlite3-journal")):
                            continue
                        full = Path(dirpath) / fn
                        if full.is_symlink() or not full.is_file():
                            continue
                        rel_posix = full.relative_to(root).as_posix()
                        if rel_posix in sqlite_rel_set or rel_posix in manifest_files:
                            continue
                        _add_regular_file(rel_posix, full)

            manifest = {
                "format": "open-anime-assistant-backup",
                "version": FORMAT_VERSION,
                "created_at": datetime.now(timezone.utc).isoformat(),
                "file_count": len(manifest_files),
                "files": manifest_files,
            }
            manifest_bytes = json.dumps(manifest, indent=2, sort_keys=True).encode("utf-8")
            m_info = tarfile.TarInfo(name=MANIFEST_NAME)
            m_info.size = len(manifest_bytes)
            m_info.mtime = int(datetime.now(timezone.utc).timestamp())
            m_info.mode = 0o600
            tf.addfile(m_info, io.BytesIO(manifest_bytes))

        os.replace(tmp_archive, target_archive)
        _set_owner_only(target_archive)
    except Exception:
        try:
            tmp_archive.unlink(missing_ok=True)
        except OSError:
            pass
        raise

    return {
        "archive": str(target_archive),
        "file_count": len(manifest_files),
        "total_bytes": sum(m["size"] for m in manifest_files.values()),
        "manifest": manifest,
    }


def verify_backup(archive_path: str | Path) -> dict[str, Any]:
    """Validate tar member safety (no traversal/symlinks) and verify all SHA-256 checksums."""
    archive = Path(archive_path).resolve()
    if not archive.is_file():
        raise BackupRestoreError(f"Backup archive not found: {archive}")

    seen_hashes: dict[str, tuple[str, int]] = {}
    manifest: dict[str, Any] | None = None
    total_bytes = 0

    with tarfile.open(archive, mode="r:gz") as tf:
        for member in tf.getmembers():
            rel = _validate_archive_member_path(member.name)
            if not member.isfile():
                raise BackupRestoreError(
                    f"Non-regular tar member rejected (symlinks/devices disallowed): {rel!r}"
                )
            if member.size < 0 or member.size > MAX_MEMBER_BYTES:
                raise BackupRestoreError(f"Archive member exceeds size limit: {rel!r}")
            total_bytes += member.size
            if total_bytes > MAX_TOTAL_BYTES:
                raise BackupRestoreError("Archive exceeds maximum allowed uncompressed size.")

            extracted = tf.extractfile(member)
            if extracted is None:
                raise BackupRestoreError(f"Could not read archive member: {rel!r}")
            data = extracted.read()
            if len(data) != member.size:
                raise BackupRestoreError(f"Size mismatch reading archive member: {rel!r}")

            if rel == MANIFEST_NAME:
                try:
                    manifest = json.loads(data.decode("utf-8"))
                except Exception as exc:
                    raise BackupRestoreError(f"Invalid manifest.json: {exc}") from exc
            else:
                seen_hashes[rel] = (_sha256_bytes(data), len(data))

    if not isinstance(manifest, dict) or manifest.get("format") != "open-anime-assistant-backup":
        raise BackupRestoreError("Archive is missing a valid open-anime-assistant manifest.json.")

    expected_files = manifest.get("files")
    if not isinstance(expected_files, dict):
        raise BackupRestoreError("Manifest 'files' map is missing or invalid.")

    if set(seen_hashes.keys()) != set(expected_files.keys()):
        missing = sorted(set(expected_files.keys()) - set(seen_hashes.keys()))
        extra = sorted(set(seen_hashes.keys()) - set(expected_files.keys()))
        raise BackupRestoreError(
            f"Archive file set does not match manifest (missing={missing}, extra={extra})."
        )

    for rel, meta in expected_files.items():
        actual_sha, actual_size = seen_hashes[rel]
        if actual_sha != meta.get("sha256") or actual_size != meta.get("size"):
            raise BackupRestoreError(f"SHA-256 checksum mismatch for {rel!r}.")

    return {
        "ok": True,
        "archive": str(archive),
        "created_at": manifest.get("created_at"),
        "file_count": len(seen_hashes),
        "total_bytes": sum(sz for _, sz in seen_hashes.values()),
    }


def restore_backup(
    archive_path: str | Path,
    target_dir: str | Path = ".",
    *,
    force: bool = False,
    pre_backup: bool = True,
) -> dict[str, Any]:
    """Verify and safely extract a snapshot archive into target_dir."""
    verified = verify_backup(archive_path)
    archive = Path(archive_path).resolve()
    target = Path(target_dir).resolve()
    target.mkdir(parents=True, exist_ok=True)

    existing_markers = [
        target / name
        for name in ("conf.yaml", ".llm_providers.sqlite3", ".llm_provider_secret.key")
        if (target / name).exists()
    ]
    if existing_markers and not force:
        raise BackupRestoreError(
            f"Target directory {target} already contains active state "
            f"({', '.join(p.name for p in existing_markers)}). Pass --force to overwrite."
        )

    pre_backup_path: str | None = None
    if existing_markers and pre_backup:
        stamp = datetime.now(timezone.utc).strftime("%Y%m%d_%H%M%S")
        auto_out = target / "backups" / f"pre_restore_{stamp}.tar.gz"
        snap = create_backup(target, auto_out)
        pre_backup_path = snap["archive"]

    restored_files: list[str] = []
    canon_target = target.resolve()

    with tarfile.open(archive, mode="r:gz") as tf:
        for member in tf.getmembers():
            rel = _validate_archive_member_path(member.name)
            if rel == MANIFEST_NAME:
                continue
            dest = (canon_target / rel).resolve()
            if not dest.is_relative_to(canon_target) or dest == canon_target:
                raise BackupRestoreError(f"Refusing to extract outside target root: {rel!r}")
            if dest.is_symlink():
                raise BackupRestoreError(f"Refusing to overwrite symlink at destination: {rel!r}")

            dest.parent.mkdir(parents=True, exist_ok=True)
            # Remove stale SQLite WAL/SHM siblings before replacing a SQLite DB
            if rel.endswith(".sqlite3"):
                for sfx in ("-wal", "-shm", "-journal"):
                    sib = Path(str(dest) + sfx)
                    if sib.is_file() and not sib.is_symlink():
                        sib.unlink(missing_ok=True)

            src_fh = tf.extractfile(member)
            if src_fh is None:
                continue
            data = src_fh.read()

            if rel == ".custom_commands.json":
                try:
                    raw_cmds = json.loads(data.decode("utf-8"))
                    items = raw_cmds.get("commands", []) if isinstance(raw_cmds, dict) else []
                    sys_src = str(Path(__file__).resolve().parents[1] / "src")
                    if sys_src not in sys.path:
                        sys.path.insert(0, sys_src)
                    from open_assistant.commands.store import CustomCommand

                    for entry in items:
                        CustomCommand.model_validate(entry)
                except Exception as exc:
                    raise BackupRestoreError(
                        f"Unsafe or invalid .custom_commands.json in backup archive: {exc}"
                    ) from exc

            tmp_fd, tmp_dest_str = tempfile.mkstemp(
                prefix=".restore_", dir=str(dest.parent)
            )
            os.close(tmp_fd)
            tmp_dest = Path(tmp_dest_str)
            try:
                tmp_dest.write_bytes(data)
                if _is_sensitive_relpath(rel):
                    _set_owner_only(tmp_dest)
                else:
                    try:
                        os.chmod(tmp_dest, 0o644)
                    except OSError:
                        pass
                os.replace(tmp_dest, dest)
            except Exception:
                tmp_dest.unlink(missing_ok=True)
                raise
            restored_files.append(rel)

    return {
        "ok": True,
        "restored_count": len(restored_files),
        "target_dir": str(canon_target),
        "pre_restore_backup": pre_backup_path,
        "source_created_at": verified.get("created_at"),
    }


def _build_cli() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        description="Open Anime Assistant homelab backup, verification & restore utility."
    )
    sub = parser.add_subparsers(dest="cmd", required=True)

    p_bak = sub.add_parser("backup", help="Create a verified .tar.gz snapshot")
    p_bak.add_argument("--root", default=".", help="Project root directory (default: .)")
    p_bak.add_argument("--out", default=None, help="Output .tar.gz path")
    p_bak.add_argument(
        "--no-workspaces",
        action="store_true",
        help="Skip generated_files/ workspace artifacts (still backs up Brain SQLite DB)",
    )

    p_ver = sub.add_parser("verify", help="Verify archive safety and SHA-256 checksums")
    p_ver.add_argument("archive", help="Path to backup .tar.gz archive")

    p_res = sub.add_parser("restore", help="Verify and restore a backup archive")
    p_res.add_argument("archive", help="Path to backup .tar.gz archive")
    p_res.add_argument("--target", default=".", help="Destination root directory (default: .)")
    p_res.add_argument("--force", action="store_true", help="Overwrite existing files in target")
    p_res.add_argument(
        "--no-pre-backup",
        action="store_true",
        help="Skip automatic pre-restore safety snapshot",
    )
    return parser


def main(argv: list[str] | None = None) -> int:
    parser = _build_cli()
    args = parser.parse_args(argv)
    try:
        if args.cmd == "backup":
            res = create_backup(
                args.root,
                args.out,
                include_workspaces=not args.no_workspaces,
            )
            print(
                f"Backup created: {res['archive']} "
                f"({res['file_count']} files, {res['total_bytes']} bytes)"
            )
        elif args.cmd == "verify":
            res = verify_backup(args.archive)
            print(
                f"Backup verified OK: {res['archive']} "
                f"({res['file_count']} files, created {res['created_at']})"
            )
        elif args.cmd == "restore":
            res = restore_backup(
                args.archive,
                args.target,
                force=args.force,
                pre_backup=not args.no_pre_backup,
            )
            print(
                f"Restored {res['restored_count']} files into {res['target_dir']}"
                + (f" (pre-restore backup: {res['pre_restore_backup']})" if res["pre_restore_backup"] else "")
            )
        return 0
    except BackupRestoreError as exc:
        print(f"Error: {exc}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())

