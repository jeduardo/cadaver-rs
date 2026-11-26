#!/usr/bin/env python3
import os
import socket
import sys
from pathlib import Path

path = Path(sys.argv[1])
path.unlink()
editor_socket = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
editor_socket.bind(str(path))
editor_socket.close()
modified = path.stat().st_mtime + 2
os.utime(path, (modified, modified))
