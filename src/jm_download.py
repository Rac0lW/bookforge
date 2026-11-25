"""Bridge to the user's installed jmcomic. No dependency installation."""
import sys
from pathlib import Path

import jmcomic

# Pages that must be re-encoded (descrambled or format-converted) become lossless WebP;
# pages already served as WebP keep their original bytes.
_save_image = jmcomic.JmImageTool.save_image.__func__
jmcomic.JmImageTool.save_image = classmethod(
    lambda cls, image, filepath: image.save(filepath, lossless=True)
    if str(filepath).lower().endswith(".webp") else _save_image(cls, image, filepath))

kind, jm_id, destination = sys.argv[1:]
root = Path(destination)
option = jmcomic.JmOption.construct({
    "log": False,
    "dir_rule": {"base_dir": str(root / "download"), "rule": "Bd/Pindex"},
    "download": {"image": {"decode": True, "suffix": ".webp"},
                 "threading": {"photo": 1, "image": 4}},
})
detail, downloader = getattr(jmcomic, "download_" + kind)(jm_id, option)
photos = [detail] if kind == "photo" else list(detail)
successful = downloader.download_success_dict
pages = []
for photo in photos:
    images = successful.get(photo.from_album, {}).get(photo, [])
    if not images or len(images) != len(photo):
        raise RuntimeError("章节图片下载不完整，停止生成 EPUB")
    for filename, image in sorted(images, key=lambda item: item[1].index):
        source = Path(filename)
        if source.suffix.lower() not in {".jpg", ".jpeg", ".png", ".webp"}:
            raise RuntimeError("不支持的 JM 图片格式：" + source.suffix)
        pages.append(source)
if not pages:
    raise RuntimeError("JM 下载没有图片")
for index, source in enumerate(pages, 1):
    source.rename(root / f"{index:08d}{source.suffix.lower()}")
(root / "title.txt").write_text(detail.name, encoding="utf-8")
