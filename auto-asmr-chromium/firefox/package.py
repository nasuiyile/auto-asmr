import json
from pathlib import Path
from zipfile import ZIP_DEFLATED, ZipFile

root = Path(__file__).resolve().parent.parent
extension = root / "extension"
manifest = json.loads((extension / "manifest.json").read_text(encoding="utf-8"))
del manifest["minimum_chrome_version"]
manifest["description"] = "实时处理网页中可访问的音视频，戴耳机听双耳 ASMR 效果。引擎和配置文件与桌面版相同。"
manifest["permissions"] = ["activeTab", "scripting", "storage"]
manifest["background"] = {"scripts": ["firefox.js"]}
manifest["browser_specific_settings"] = {
    "gecko": {
        "id": "auto-asmr@auto-asmr",
        "strict_min_version": "140.0",
        "data_collection_permissions": {"required": ["none"]},
    }
}
manifest["web_accessible_resources"] = [
    {"resources": ["worklet.js", "asmr.wasm"], "matches": ["<all_urls>"]}
]

dist = root / "dist"
dist.mkdir(exist_ok=True)
with ZipFile(dist / "auto-asmr-firefox.zip", "w", ZIP_DEFLATED) as package:
    package.writestr("manifest.json", json.dumps(manifest, ensure_ascii=False, indent=2) + "\n")
    files = ["popup.html", "popup.js", "options.html", "options.js", "schema.js", "style.css", "asmr.js", "asmr.wasm", "worklet.js"]
    for name in files + list(manifest["icons"].values()):
        package.write(extension / name, name)
    for name in ["firefox.js", "media.js"]:
        package.write(root / "firefox" / name, name)
    package.write(root.parent / "LICENSE", "LICENSE")
