#!/usr/bin/python3
# SPDX-License-Identifier: GPL-2.0-only
"""What another user of the Mac can try against the server of a `bcm mount`: for scripts/mount-trial.sh, which runs it as
that user, and as its own against a server that has to answer, to see that the calls are right ones.

usage: mount-attack.py calls ADDRESS PATH UID HANDLE   calls for the mounted PATH that say they are of the user UID, with
                                                       HANDLE, the root's in hex, and with invented ones. A line for each
       mount-attack.py handle ADDRESS PATH UID         the root's handle in hex, from a server that gives it to the user UID
       mount-attack.py crowd PORT SECONDS              as many connections as it gets, always new ones
       mount-attack.py relay SOCKET SECONDS            a port, which it prints, that leads anybody to SOCKET: a door without a
                                                      guard, at which the calls have to succeed
       mount-attack.py squat PORT SECONDS              tries to listen at PORT until it can, and says who connects then
ADDRESS is a port of this Mac or the path of a socket."""
import os
import socket
import struct
import sys
import threading
import time

NFS, MOUNT = 100003, 100005
LOCAL = "127.0.0.1"


def opaque(data):
    return struct.pack(">I", len(data)) + data + bytes(-len(data) % 4)


def message(program, version, procedure, uid, args):
    user = struct.pack(">I", 0) + opaque(b"") + struct.pack(">III", uid, 20, 0)
    call = struct.pack(">6I", 7, 0, 2, program, version, procedure)
    call += struct.pack(">I", 1) + opaque(user) + struct.pack(">II", 0, 0) + args
    return struct.pack(">I", 0x80000000 | len(call)) + call


def connect(address):
    if address.isdigit():
        return socket.create_connection((LOCAL, int(address)), 10)
    s = socket.socket(socket.AF_UNIX)
    s.settimeout(10)
    s.connect(address)
    return s


def whole(s, size):
    data = b""
    while len(data) < size:
        more = s.recv(size - len(data))
        if not more:
            raise ConnectionResetError
        data += more
    return data


def asked(address, call):
    """What came back, in a word or two."""
    try:
        s = connect(address)
    except OSError as e:
        return "NOT CONNECTED %s" % e
    with s:
        try:
            s.sendall(call)
            size = struct.unpack(">I", whole(s, 4))[0] & 0x7FFFFFFF
            answer = whole(s, size)
        except socket.timeout:
            return "silent"
        except OSError:
            return "closed"
    words = struct.unpack(">%dI" % (len(answer) // 4), answer[: len(answer) // 4 * 4])
    # whether it was accepted, by whom, and how; then the status, which an unmount has not
    return "answer %s" % " ".join(str(w) for w in (words[2],) + words[5:7])


def calls(address, path, uid, handle):
    uid, root, path = int(uid), bytes.fromhex(handle), opaque(os.fsencode(path))
    near = bytes([root[0] ^ 1]) + root[1:]
    page = struct.pack(">QQII", 0, 0, 4096, 8192)
    for name, call in (
        ("null", message(NFS, 3, 0, uid, b"")),
        ("mount", message(MOUNT, 3, 1, uid, path)),
        ("mount as root", message(MOUNT, 3, 1, 0, path)),
        ("attributes", message(NFS, 3, 1, uid, opaque(root))),
        ("names", message(NFS, 3, 17, uid, opaque(root) + page)),
        ("names as root", message(NFS, 3, 17, 0, opaque(root) + page)),
        ("nearly right handle", message(NFS, 3, 1, uid, opaque(near))),
        ("invented handle", message(NFS, 3, 1, uid, opaque(bytes(28)))),
        ("no handle", message(NFS, 3, 1, uid, opaque(b""))),
        ("unmount", message(MOUNT, 3, 3, uid, path)),
        ("unmount as root", message(MOUNT, 1, 3, 0, path)),
    ):
        print("%s: %s" % (name, asked(address, call)), flush=True)


def handle(address, path, uid):
    with connect(address) as s:
        s.sendall(message(MOUNT, 3, 1, int(uid), opaque(os.fsencode(path))))
        answer = whole(s, struct.unpack(">I", whole(s, 4))[0] & 0x7FFFFFFF)
    size = struct.unpack(">I", answer[28:32])[0]
    print(answer[32 : 32 + size].hex())


def crowd(port, seconds):
    held, made, end = [], 0, time.monotonic() + float(seconds)
    print("begins", flush=True)
    while time.monotonic() < end:
        try:
            s = connect(port)
            made += 1
            s.sendall(b"\x80")  # the beginning of a call, and no more
            held.append(s)
        except OSError:
            time.sleep(0.01)
        if len(held) >= 100:
            held.pop(0).close()
    print("made %d" % made)


def carry(source, target):
    try:
        while data := source.recv(65536):
            target.sendall(data)
    except OSError:
        pass
    # whichever way ends first ends both
    for s in (source, target):
        try:
            s.shutdown(socket.SHUT_RDWR)
        except OSError:
            pass


def relay(path, seconds):
    end = time.monotonic() + float(seconds)
    listener = socket.create_server((LOCAL, 0))
    print("port %d" % listener.getsockname()[1], flush=True)
    while (left := end - time.monotonic()) > 0:
        listener.settimeout(left)
        try:
            client, _ = listener.accept()
        except socket.timeout:
            return
        client.settimeout(None)
        try:
            server = connect(path)
        except OSError:
            client.close()
            continue
        server.settimeout(None)
        for ends in ((client, server), (server, client)):
            threading.Thread(target=carry, args=ends, daemon=True).start()


def squat(port, seconds):
    end, tried = time.monotonic() + float(seconds), 0
    print("begins", flush=True)
    while True:
        s = socket.socket()
        s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEPORT, 1)
        tried += 1
        try:
            s.bind((LOCAL, int(port)))
            s.listen(8)
            break
        except OSError:
            s.close()
        if time.monotonic() > end:
            print("never listened, tried %d" % tried)
            return
        time.sleep(0.005)
    print("listens after %d" % tried, flush=True)
    s.settimeout(max(1, end - time.monotonic()))
    try:
        client, _ = s.accept()
        client.settimeout(5)
        print("CONNECTED, and sent %r" % client.recv(100))
    except OSError:
        print("nobody connected")


if __name__ == "__main__":
    {"calls": calls, "handle": handle, "crowd": crowd, "relay": relay, "squat": squat}[sys.argv[1]](*sys.argv[2:])
