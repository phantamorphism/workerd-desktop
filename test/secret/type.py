# Runs a command in a terminal of its own, types what's given once it asks, and says what showed there.
import json, os, pty, select, subprocess, sys, termios, time
keys, command = sys.argv[1].encode().decode("unicode_escape").encode("latin-1"), sys.argv[2:]
pid, fd = pty.fork()
if pid == 0:
    os.execvp(command[0], command)
shown, typed, seen, end = b"", False, "", time.time() + 20
while time.time() < end:
    if select.select([fd], [], [], 0.1)[0]:
        try:
            piece = os.read(fd, 4096)
        except OSError:
            break
        if not piece:
            break
        shown += piece
    if not typed and b"show): " in shown:
        time.sleep(0.2)
        for i in range(0, len(keys) - 1, 512):
            os.write(fd, keys[i:min(i + 512, len(keys) - 1)])
            time.sleep(0.02)
        # While it's at work, and without this program itself.
        every = subprocess.run(["ps", "-ax", "-o", "args"], capture_output=True, text=True).stdout.splitlines()
        seen, typed = "\n".join(p for p in every if "type.py" not in p), True
        os.write(fd, keys[-1:])
code = os.waitstatus_to_exitcode(os.waitpid(pid, 0)[1])
try:
    after = bool(termios.tcgetattr(fd)[3] & termios.ECHO)
except (termios.error, OSError):
    after = None
print(json.dumps({"code": code, "shown": shown.decode(), "ps": seen, "after": after}))
