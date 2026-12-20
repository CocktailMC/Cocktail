"""Render download routes from the files actually staged for publication."""
import re
import sys
from pathlib import Path
from urllib.parse import quote


def download_table(dist: Path, tag: str) -> str:
    if not re.fullmatch(r"v[0-9][a-zA-Z0-9.+-]*", tag):
        raise ValueError("Invalid release tag")
    base = f"https://github.com/CocktailMC/Cocktail/releases/download/{tag}/"
    rows = ["## 下载", "", "请从同一版本选择安装器和应用包，下载后核对 "
            f"[SHA256SUMS]({base}SHA256SUMS)。代理下载由第三方 GH-Proxy 提供。", "",
            "| 文件 | 下载方式 |", "|---|---|"]
    for path in sorted(dist.glob("Cocktail.*")):
        if not path.is_file() or not re.fullmatch(r"Cocktail\.[a-zA-Z0-9.+_-]+", path.name):
            raise ValueError(f"Invalid release asset: {path.name}")
        url = base + quote(path.name, safe="")
        rows.append(f"| {path.name} | [V4 加速](https://v4.gh-proxy.org/{url}) · "
                    f"[备用代理](https://gh-proxy.com/{url}) · [GitHub 直连]({url}) |")
    return "\n".join(rows)


if __name__ == "__main__":
    print(download_table(Path("dist"), sys.argv[1]))
