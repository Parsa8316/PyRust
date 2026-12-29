import bdb
import json
import os
import sys
import threading
import traceback

MAX_REPR_CHARS = 200
MAX_CHILDREN = 100

_proto_in = sys.stdin.buffer
_proto_out = sys.stdout.buffer
_out_lock = threading.Lock()
_seq = 1


def _send(msg):
    global _seq
    with _out_lock:
        if "seq" not in msg:
            msg["seq"] = _seq
            _seq += 1
        body = json.dumps(msg, ensure_ascii=False).encode("utf-8")
        header = f"Content-Length: {len(body)}\r\n\r\n".encode("ascii")
        try:
            _proto_out.write(header)
            _proto_out.write(body)
            _proto_out.flush()
        except Exception:
            pass


def _send_event(event, body=None):
    msg = {"type": "event", "event": event}
    if body is not None:
        msg["body"] = body
    _send(msg)


def _send_response(req, success=True, body=None, message=None):
    msg = {
        "type": "response",
        "request_seq": req.get("seq", 0),
        "success": success,
        "command": req.get("command", ""),
    }
    if body is not None:
        msg["body"] = body
    if message is not None:
        msg["message"] = message
    _send(msg)


def _safe_repr(val):
    try:
        r = repr(val)
    except Exception as exc:
        r = f"<repr failed: {exc}>"
    if len(r) > MAX_REPR_CHARS:
        r = r[:MAX_REPR_CHARS] + "..."
    return r


def _is_expandable(val):
    if isinstance(val, (dict, list, tuple, set, frozenset)):
        return len(val) > 0
    if isinstance(val, (int, float, bool, str, bytes, type(None))):
        return False
    return hasattr(val, "__dict__") and bool(getattr(val, "__dict__", None))


def _norm_path(path):
    return os.path.normcase(os.path.normpath(os.path.abspath(path)))


class _OutputRedirect:
    def __init__(self, category):
        self._category = category

    def write(self, data):
        if data:
            _send_event("output", {"category": self._category, "output": str(data)})
        return len(data)

    def flush(self):
        pass

    def isatty(self):
        return False


class _AdapterState:
    def __init__(self):
        self.program = None
        self.args = []
        self.cwd = None
        self.just_my_code = True
        self.breakpoints = {}  # norm_path -> set(int)
        self.resume_event = threading.Event()
        self.next_action = ("continue", None)
        self.pause_requested = False
        self.terminating = False
        self.lock = threading.Lock()
        self.frames_by_id = {}
        self.vars_by_ref = {}
        self.next_ref = 1
        self.current_frames = []
        self.dbg = None
        self.worker = None

    def alloc_ref(self, obj):
        ref = self.next_ref
        self.next_ref += 1
        self.vars_by_ref[ref] = obj
        return ref

    def reset_pause_refs(self):
        self.frames_by_id.clear()
        self.vars_by_ref.clear()
        self.next_ref = 1
        self.current_frames = []


_state = _AdapterState()
_SELF_FILE = _norm_path(__file__) if "__file__" in globals() else "<string>"


class _PyRustBdb(bdb.Bdb):
    def __init__(self):
        super().__init__()
        self._started_user = False

    def canonic(self, filename):
        if filename.startswith("<") and filename.endswith(">"):
            return filename
        return _norm_path(filename)

    def _is_internal_frame(self, frame):
        fn = frame.f_code.co_filename
        if fn in ("<string>", "<frozen importlib._bootstrap>", "<frozen importlib._bootstrap_external>"):
            return True
        if fn.startswith("<frozen"):
            return True
        nfn = _norm_path(fn)
        if nfn == _SELF_FILE or nfn.endswith(os.sep + "bdb.py"):
            return True
        return False

    def _has_user_bp(self, frame):
        nfn = _norm_path(frame.f_code.co_filename)
        with _state.lock:
            bps = _state.breakpoints.get(nfn)
            return bool(bps and frame.f_lineno in bps)

    def user_line(self, frame):
        if _state.terminating:
            self.set_quit()
            return
        if self._is_internal_frame(frame):
            return

        if _state.pause_requested:
            reason = "pause"
            _state.pause_requested = False
        elif self._has_user_bp(frame):
            reason = "breakpoint"
        elif self.stopframe is not None or self.stoplineno != -1:
            reason = "step"
        elif self.returnframe is not None:
            reason = "step"
        else:
            return

        if not self._started_user and reason == "step":
            return

        _state.reset_pause_refs()
        chain = []
        f = frame
        while f is not None:
            if not self._is_internal_frame(f):
                chain.append(f)
            f = f.f_back

        for idx, fr in enumerate(chain, start=1):
            _state.frames_by_id[idx] = fr
            _state.current_frames.append(
                {
                    "id": idx,
                    "name": fr.f_code.co_name,
                    "source": {"path": os.path.abspath(fr.f_code.co_filename)},
                    "line": fr.f_lineno,
                    "column": 1,
                }
            )

        _state.resume_event.clear()
        _send_event(
            "stopped",
            {"reason": reason, "threadId": 1, "allThreadsStopped": True},
        )
        _state.resume_event.wait()

        if _state.terminating:
            self.set_quit()
            return

        action, target_frame = _state.next_action
        target = target_frame if target_frame is not None else frame
        if action == "next":
            self.set_next(target)
        elif action == "stepIn":
            self.set_step()
        elif action == "stepOut":
            self.set_return(target)
        else:
            self.set_continue()

    def user_exception(self, frame, exc_info):
        if self._is_internal_frame(frame):
            return
        exc_text = "".join(traceback.format_exception_only(exc_info[0], exc_info[1])).strip()
        _send_event("output", {"category": "stderr", "output": exc_text + "\n"})


def _apply_breakpoints(dbg, path, lines):
    npath = _norm_path(path)
    with _state.lock:
        _state.breakpoints[npath] = set(int(l) for l in lines if int(l) > 0)
    if dbg is None:
        return [{"verified": True, "line": int(l)} for l in lines if int(l) > 0]
    dbg.clear_all_file_breaks(npath)
    results = []
    for l in lines:
        li = int(l)
        if li <= 0:
            continue
        err = dbg.set_break(npath, li)
        results.append({"verified": err is None, "line": li})
    return results


def _run_debuggee():
    program = _norm_path(_state.program)
    cwd = _state.cwd or os.path.dirname(program)
    if os.path.isdir(cwd):
        os.chdir(cwd)
    prog_dir = os.path.dirname(program)
    if prog_dir and prog_dir not in sys.path:
        sys.path.insert(0, prog_dir)
    sys.argv = [program] + list(_state.args)

    orig_out = sys.stdout
    orig_err = sys.stderr
    sys.stdout = _OutputRedirect("stdout")
    sys.stderr = _OutputRedirect("stderr")

    dbg = _PyRustBdb()
    _state.dbg = dbg
    with _state.lock:
        bp_snapshot = list(_state.breakpoints.items())
    for bpath, blines in bp_snapshot:
        nbpath = _norm_path(bpath)
        for li in blines:
            dbg.set_break(nbpath, li)

    exit_code = 0
    try:
        with open(program, "r", encoding="utf-8-sig") as fh:
            source = fh.read()
        code = compile(source, program, "exec")
        globs = {"__name__": "__main__", "__file__": os.path.abspath(_state.program), "__package__": None}
        dbg._started_user = True
        dbg.reset()
        dbg.set_continue()
        sys.settrace(dbg.trace_dispatch)
        try:
            exec(code, globs, globs)
        finally:
            sys.settrace(None)
    except bdb.BdbQuit:
        pass
    except SystemExit as exc:
        if isinstance(exc.code, int):
            exit_code = exc.code
        elif exc.code:
            _send_event("output", {"category": "stderr", "output": str(exc.code) + "\n"})
            exit_code = 1
    except Exception:
        tb = traceback.format_exc()
        _send_event("output", {"category": "stderr", "output": tb})
        exit_code = 1
    finally:
        sys.stdout = orig_out
        sys.stderr = orig_err
        _send_event("exited", {"exitCode": exit_code})
        _send_event("terminated")


def _list_children(container):
    items = []
    if isinstance(container, dict):
        pairs = list(container.items())[:MAX_CHILDREN]
        for k, v in pairs:
            ref = _state.alloc_ref(v) if _is_expandable(v) else 0
            items.append(
                {
                    "name": str(k),
                    "value": _safe_repr(v),
                    "type": type(v).__name__,
                    "variablesReference": ref,
                }
            )
    elif isinstance(container, (list, tuple)):
        for i, v in enumerate(container[:MAX_CHILDREN]):
            ref = _state.alloc_ref(v) if _is_expandable(v) else 0
            items.append(
                {
                    "name": f"[{i}]",
                    "value": _safe_repr(v),
                    "type": type(v).__name__,
                    "variablesReference": ref,
                }
            )
    elif isinstance(container, (set, frozenset)):
        for i, v in enumerate(list(container)[:MAX_CHILDREN]):
            ref = _state.alloc_ref(v) if _is_expandable(v) else 0
            items.append(
                {
                    "name": f"[{i}]",
                    "value": _safe_repr(v),
                    "type": type(v).__name__,
                    "variablesReference": ref,
                }
            )
    elif isinstance(container, tuple) and len(container) == 2 and container[0] == "__scope__":
        mapping = container[1]
        for k in list(mapping.keys())[:MAX_CHILDREN]:
            if str(k).startswith("__"):
                continue
            v = mapping[k]
            ref = _state.alloc_ref(v) if _is_expandable(v) else 0
            items.append(
                {
                    "name": str(k),
                    "value": _safe_repr(v),
                    "type": type(v).__name__,
                    "variablesReference": ref,
                }
            )
    else:
        obj_dict = getattr(container, "__dict__", {})
        for k in list(obj_dict.keys())[:MAX_CHILDREN]:
            v = obj_dict[k]
            ref = _state.alloc_ref(v) if _is_expandable(v) else 0
            items.append(
                {
                    "name": str(k),
                    "value": _safe_repr(v),
                    "type": type(v).__name__,
                    "variablesReference": ref,
                }
            )
    return items


def _read_message():
    headers = {}
    while True:
        line = _proto_in.readline()
        if not line:
            return None
        if line in (b"\r\n", b"\n"):
            break
        parts = line.decode("ascii", errors="replace").split(":", 1)
        if len(parts) == 2:
            headers[parts[0].strip().lower()] = parts[1].strip()
    length = int(headers.get("content-length", "0"))
    if length <= 0:
        return None
    buf = b""
    while len(buf) < length:
        chunk = _proto_in.read(length - len(buf))
        if not chunk:
            return None
        buf += chunk
    return json.loads(buf.decode("utf-8"))


def _main():
    while True:
        req = _read_message()
        if req is None:
            break
        cmd = req.get("command", "")
        args = req.get("arguments") or {}

        if cmd == "initialize":
            _send_response(
                req,
                True,
                {
                    "supportsConfigurationDoneRequest": True,
                    "supportsEvaluateForHovers": True,
                },
            )
            _send_event("initialized")
        elif cmd == "launch":
            _state.program = args.get("program")
            _state.args = args.get("args") or []
            _state.cwd = args.get("cwd")
            _state.just_my_code = bool(args.get("justMyCode", True))
            _send_response(req, True)
        elif cmd == "setBreakpoints":
            src = args.get("source") or {}
            path = src.get("path") or ""
            bps = args.get("breakpoints") or []
            lines = [b.get("line", 0) for b in bps]
            verified = _apply_breakpoints(_state.dbg, path, lines)
            _send_response(req, True, {"breakpoints": verified})
        elif cmd == "configurationDone":
            _send_response(req, True)
            if _state.worker is None and _state.program:
                _state.worker = threading.Thread(target=_run_debuggee, daemon=True)
                _state.worker.start()
        elif cmd == "threads":
            _send_response(req, True, {"threads": [{"id": 1, "name": "MainThread"}]})
        elif cmd == "stackTrace":
            _send_response(
                req,
                True,
                {
                    "stackFrames": _state.current_frames,
                    "totalFrames": len(_state.current_frames),
                },
            )
        elif cmd == "scopes":
            fid = int(args.get("frameId", 1))
            frame = _state.frames_by_id.get(fid)
            scopes = []
            if frame is not None:
                lref = _state.alloc_ref(("__scope__", dict(frame.f_locals)))
                gref = _state.alloc_ref(("__scope__", dict(frame.f_globals)))
                scopes.append(
                    {"name": "Locals", "variablesReference": lref, "expensive": False}
                )
                scopes.append(
                    {"name": "Globals", "variablesReference": gref, "expensive": True}
                )
            _send_response(req, True, {"scopes": scopes})
        elif cmd == "variables":
            ref = int(args.get("variablesReference", 0))
            container = _state.vars_by_ref.get(ref)
            if isinstance(container, tuple) and len(container) == 2 and container[0] == "__scope__":
                mapping = container[1]
                vars_list = []
                for k in list(mapping.keys())[:MAX_CHILDREN]:
                    if str(k).startswith("__"):
                        continue
                    v = mapping[k]
                    cref = _state.alloc_ref(v) if _is_expandable(v) else 0
                    vars_list.append(
                        {
                            "name": str(k),
                            "value": _safe_repr(v),
                            "type": type(v).__name__,
                            "variablesReference": cref,
                        }
                    )
            elif container is None:
                vars_list = []
            else:
                vars_list = _list_children(container)
            _send_response(req, True, {"variables": vars_list})
        elif cmd == "evaluate":
            expr = args.get("expression", "")
            fid = args.get("frameId")
            frame = _state.frames_by_id.get(int(fid)) if fid is not None else None
            if frame is None and _state.frames_by_id:
                frame = _state.frames_by_id.get(1)
            if frame is None:
                _send_response(req, False, message="No active frame available.")
            else:
                try:
                    val = eval(expr, frame.f_globals, frame.f_locals)
                    _send_response(
                        req,
                        True,
                        {
                            "result": _safe_repr(val),
                            "type": type(val).__name__,
                            "variablesReference": 0,
                        },
                    )
                except Exception as exc:
                    _send_response(req, False, message=str(exc))
        elif cmd == "continue":
            _state.next_action = ("continue", None)
            _state.resume_event.set()
            _send_response(req, True, {"allThreadsContinued": True})
        elif cmd == "next":
            _state.next_action = ("next", _state.frames_by_id.get(1))
            _state.resume_event.set()
            _send_response(req, True)
        elif cmd == "stepIn":
            _state.next_action = ("stepIn", _state.frames_by_id.get(1))
            _state.resume_event.set()
            _send_response(req, True)
        elif cmd == "stepOut":
            _state.next_action = ("stepOut", _state.frames_by_id.get(1))
            _state.resume_event.set()
            _send_response(req, True)
        elif cmd == "pause":
            _state.pause_requested = True
            _send_response(req, True)
        elif cmd == "disconnect":
            _state.terminating = True
            _state.resume_event.set()
            _send_response(req, True)
            break
        else:
            _send_response(req, False, message=f"Unsupported command: {cmd}")


if __name__ == "__main__":
    _main()
