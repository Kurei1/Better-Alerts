import argparse
import copy
import json
import os
import shutil
import struct
import subprocess
import sys
from pathlib import Path

DEFAULT_ASAR = Path(r"C:\Program Files\Streamlabs OBS\resources\app.asar")

ANCHORS = [
    (
        'availableAllowlistedTypes=[{description:"Image",value:"image_source"},',
        'availableAllowlistedTypes=[{description:"Native Alert Player",value:"native_alert_player"},{description:"Image",value:"image_source"},',
    ),
    (
        "SourceDisplayData=()=>({image_source:{",
        'SourceDisplayData=()=>({native_alert_player:{name:"Native Alert Player",description:"Hardware-accelerated multi-backend D3D11 native alert player replacing CEF browser sources.",shortDesc:"Native 60/120 FPS alerts",demoFilename:"media.png",supportList:["WebM VP9 + Alpha","ProRes 4444","WebSocket / SSE"],icon:"far fa-file-video",group:"media"},image_source:{',
    ),
    (
        'essentialSourcesOrder=["game_capture","dshow_input","ffmpeg_source"]',
        'essentialSourcesOrder=["game_capture","dshow_input","ffmpeg_source","native_alert_player"]',
    ),
    (
        '["dshow_input","ffmpeg_source","game_capture"].includes(source.value)',
        '["dshow_input","ffmpeg_source","game_capture","native_alert_player"].includes(source.value)',
    ),
    (
        'windowsSources=["image_source",',
        'windowsSources=["native_alert_player","image_source",',
    ),
]


def read_asar_header(asar_path: Path):
    with asar_path.open("rb") as f:
        hdr_prefix = f.read(16)
        if len(hdr_prefix) != 16:
            raise RuntimeError("Invalid ASAR: file too short")
        magic, header_pickle_size, _header_size, json_len = struct.unpack("<4I", hdr_prefix)
        if magic != 4:
            raise RuntimeError(f"Unexpected ASAR magic size {magic}")
        data_base = 8 + header_pickle_size
        json_bytes = f.read(json_len)
        header = json.loads(json_bytes.decode("utf-8"))
    return header, data_base


def find_renderer_bundle_key(header: dict) -> str:
    bundles = header.get("files", {}).get("bundles", {}).get("files", {})
    for name in bundles:
        if name.startswith("renderer.") and name.endswith(".js"):
            return name
    raise RuntimeError("Could not locate bundles/renderer.*.js inside app.asar")


def patch_renderer_js(text: str) -> tuple[str, bool]:
    patched = text
    changed = False
    for target, replacement in ANCHORS:
        if replacement in patched:
            continue
        count = patched.count(target)
        if count != 1:
            raise RuntimeError(
                f"Expected exactly 1 occurrence of anchor {target!r}, found {count}"
            )
        patched = patched.replace(target, replacement, 1)
        changed = True
    return patched, changed


def is_streamlabs_running() -> bool:
    try:
        res = subprocess.run(
            ["tasklist", "/FI", "IMAGENAME eq Streamlabs OBS.exe", "/NH"],
            capture_output=True,
            text=True,
            check=False,
        )
        return "Streamlabs OBS.exe" in res.stdout
    except Exception:
        return False


def rebuild_asar(
    src_asar: Path,
    dest_asar: Path,
    header: dict,
    data_base: int,
    renderer_name: str,
    patched_renderer_bytes: bytes,
):
    new_header = copy.deepcopy(header)
    copy_plan = []
    next_offset = 0

    def walk(node: dict, prefix: str):
        nonlocal next_offset
        files = node.get("files", {})
        for name, entry in files.items():
            rel = f"{prefix}/{name}" if prefix else name
            if "files" in entry:
                walk(entry, rel)
            elif entry.get("unpacked"):
                continue
            elif "offset" in entry and "size" in entry:
                old_offset = int(entry["offset"])
                old_size = int(entry["size"])
                if rel == f"bundles/{renderer_name}":
                    new_size = len(patched_renderer_bytes)
                    copy_plan.append(("bytes", patched_renderer_bytes))
                else:
                    new_size = old_size
                    copy_plan.append(("slice", old_offset, old_size))
                entry["offset"] = str(next_offset)
                entry["size"] = new_size
                next_offset += new_size

    walk(new_header, "")

    json_bytes = json.dumps(new_header, separators=(",", ":"), ensure_ascii=False).encode(
        "utf-8"
    )
    json_len = len(json_bytes)
    aligned_json_len = (json_len + 3) & ~3
    padding = b"\x00" * (aligned_json_len - json_len)
    pickle_hdr = struct.pack(
        "<4I", 4, aligned_json_len + 8, aligned_json_len + 4, json_len
    )

    tmp_path = dest_asar.with_suffix(".asar.tmp")
    with src_asar.open("rb") as src_f, tmp_path.open("wb") as out_f:
        out_f.write(pickle_hdr)
        out_f.write(json_bytes)
        out_f.write(padding)

        for item in copy_plan:
            if item[0] == "bytes":
                out_f.write(item[1])
            else:
                _, old_off, old_sz = item
                src_f.seek(data_base + old_off)
                remaining = old_sz
                while remaining > 0:
                    chunk = src_f.read(min(remaining, 1024 * 1024))
                    if not chunk:
                        raise RuntimeError("Unexpected EOF while copying ASAR payload")
                    out_f.write(chunk)
                    remaining -= len(chunk)

    os.replace(tmp_path, dest_asar)


def main():
    parser = argparse.ArgumentParser(
        description="Expose Native Alert Player inside Streamlabs Desktop Add Source -> Essentials."
    )
    parser.add_argument("--asar", type=Path, default=DEFAULT_ASAR)
    parser.add_argument("--restore", action="store_true", help="Restore <asar>.bak")
    parser.add_argument(
        "--dry-run",
        type=Path,
        default=None,
        help="Write patched ASAR to this path instead of modifying --asar",
    )
    parser.add_argument(
        "--force",
        action="store_true",
        help="Proceed without failing if Streamlabs OBS.exe check is ignored",
    )
    args = parser.parse_args()

    asar_path: Path = args.asar
    bak_path = asar_path.with_suffix(".asar.bak")
    force_local_marker = asar_path.parent.parent / "force-local-bundles"

    if args.restore:
        if not bak_path.exists():
            print(f"ERROR: Backup not found: {bak_path}", file=sys.stderr)
            return 1
        if is_streamlabs_running() and not args.force:
            print("ERROR: Close Streamlabs Desktop before restoring app.asar.", file=sys.stderr)
            return 1
        shutil.copy2(bak_path, asar_path)
        if force_local_marker.exists():
            force_local_marker.unlink()
        print(f"Restored original ASAR from {bak_path} -> {asar_path}")
        return 0

    if not asar_path.exists():
        print(f"ERROR: ASAR not found: {asar_path}", file=sys.stderr)
        return 1

    header, data_base = read_asar_header(asar_path)
    renderer_name = find_renderer_bundle_key(header)
    ent = header["files"]["bundles"]["files"][renderer_name]

    with asar_path.open("rb") as f:
        f.seek(data_base + int(ent["offset"]))
        raw_js = f.read(int(ent["size"])).decode("utf-8")

    patched_js, changed = patch_renderer_js(raw_js)
    if not changed:
        print("Already patched (native_alert_player is already in Streamlabs UI).")
        return 0

    patched_bytes = patched_js.encode("utf-8")

    if args.dry_run is not None:
        args.dry_run.parent.mkdir(parents=True, exist_ok=True)
        rebuild_asar(asar_path, args.dry_run, header, data_base, renderer_name, patched_bytes)
        print(f"Dry-run wrote patched ASAR -> {args.dry_run}")
        return 0

    if is_streamlabs_running() and not args.force:
        print(
            "ERROR: Streamlabs Desktop is currently running. Close it (or pass --force) before patching.",
            file=sys.stderr,
        )
        return 1

    if not bak_path.exists():
        shutil.copy2(asar_path, bak_path)
        print(f"Created backup -> {bak_path}")

    rebuild_asar(asar_path, asar_path, header, data_base, renderer_name, patched_bytes)
    force_local_marker.write_text("1\n", encoding="utf-8")
    print(f"Successfully patched {asar_path} (bundles/{renderer_name}) and created {force_local_marker}.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
