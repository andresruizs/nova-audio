"""Reúne las licencias de las bibliotecas que van dentro de los programas."""
import json
import pathlib
import subprocess

meta = json.loads(subprocess.check_output(["cargo", "metadata", "--format-version", "1", "--locked"]))
tree = subprocess.check_output(
    ["cargo", "tree", "--workspace", "--locked", "-e", "normal", "--prefix", "none", "-f", "{p}"], text=True
)
used = {tuple(line.split()[:2]) for line in tree.splitlines() if line}
for package in sorted(meta["packages"], key=lambda p: p["name"]):
    if package["source"] is None or (package["name"], "v" + package["version"]) not in used:
        continue
    print(f"{'=' * 78}\n{package['name']} {package['version']} ({package['license']})\n{package['repository'] or ''}\n")
    folder = pathlib.Path(package["manifest_path"]).parent
    for file in sorted(folder.iterdir()):
        if file.is_file() and file.name.upper().startswith(("LICEN", "COPYING", "COPYRIGHT", "NOTICE", "UNLICENSE")):
            print(file.read_text(encoding="utf8", errors="replace"))
