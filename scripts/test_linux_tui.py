"""Drive the signed Go installer through a Linux pseudo-terminal."""
import os
from pathlib import Path
import pty
import select
import signal
import termios
import time

script = "Cocktail-install/install.sh"
dest = Path(os.environ["COCKTAIL_INSTALL_DIR"])
pid, terminal = pty.fork()
if not pid:
    termios.tcsetwinsize(0, (40, 110))
    os.environ.update(TERM="xterm-256color", COCKTAIL_INSTALL_LANG="zh-CN")
    os.execlp("sh", "sh", script)


def expect(text):
    output = bytearray()
    deadline = time.monotonic() + 75
    while time.monotonic() < deadline:
        if not select.select([terminal], [], [], 1)[0]:
            continue
        try:
            chunk = os.read(terminal, 16384)
        except OSError:
            break
        if not chunk:
            break
        output.extend(chunk)
        if text.encode() in output:
            print("Displayed:", text)
            return
    raise AssertionError((text, output.decode(errors="replace")[-1800:]))


try:
    expect("安装 Cocktail")
    if not (dest / "app").exists():
        os.write(terminal, b"\r")
        expect("ZIP / tar.gz")
    else:
        os.write(terminal, b"s")
        expect("IP:PORT")
    os.write(terminal, b"q")
    for _ in range(100):
        status = os.waitpid(pid, os.WNOHANG)
        if status[0]:
            pid = None
            assert status[1] == 0, status
            break
        time.sleep(0.1)
    else:
        raise TimeoutError("Go installer did not exit")
finally:
    if pid:
        os.killpg(pid, signal.SIGTERM)
    os.close(terminal)
