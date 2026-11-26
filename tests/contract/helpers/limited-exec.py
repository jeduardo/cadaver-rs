#!/usr/bin/env python3
"""Set process limits before replacing the helper with a command."""
import os
import resource
import sys


def main():
    if len(sys.argv) < 4:
        raise SystemExit("usage: limited-exec.py FD_LIMIT PROCESS_LIMIT COMMAND")

    fd_limit = int(sys.argv[1])
    process_limit = int(sys.argv[2])
    command = sys.argv[3]
    if fd_limit:
        resource.setrlimit(resource.RLIMIT_NOFILE, (fd_limit, fd_limit))
    if process_limit:
        resource.setrlimit(
            resource.RLIMIT_NPROC, (process_limit, process_limit)
        )
        if os.geteuid() == 0:
            os.setgid(65534)
            os.setuid(65534)

    os.execv(command, [command, *sys.argv[4:]])


if __name__ == "__main__":
    main()
