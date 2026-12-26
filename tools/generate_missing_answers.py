#!/usr/bin/env python3
"""Generates `ios/src/loader/missing_answers.tsv`: how each function we do not have says that it failed.

Run by developers when functions are added. It needs a list of public functions we lack, each with the
type its header gives it (`library<TAB>name<TAB>type`, as the compiler's `-ast-dump` prints types).
Functions whose failing answer is known by hand are in `REFUSED`.

Main parts, in order: the failing answers by type, the hand-made list, reading a type, and the command.

Usage: `python3 tools/generate_missing_answers.py lacking_types.tsv`
"""

from __future__ import annotations

import re
import sys
from pathlib import Path

TABLE_PATH = Path(__file__).resolve().parent.parent / "ios/src/loader/missing_answers.tsv"
# Return type and the number each uses for "not possible here".
FAILURES = {
    "OSStatus": -4,
    "kern_return_t": 46,
    "vImage_Error": -21776,
    "DNSServiceErrorType": -65563,
    "OM_uint32": 1048576,
    "CVReturn": -6660,
    "IOReturn": -536870201,
}
# Libraries where "fine" is a promise even with nothing handed back.
ALWAYS_FAILING = ("Security", "GSS", "Accelerate")
# C library calls that say -1 and leave the reason in errno.
REFUSED = """
aio_read aio_readv aio_write aio_writev aio_fsync aio_suspend aio_cancel aio_return aio_error lio_listio
shmget shmat shmctl shmdt semget semop semctl semsys msgget msgsnd msgrcv msgctl msgsys shmsys openpty forkpty
posix_openpt grantpt unlockpt login_tty ptsname_r tcdrain tcflow tcsendbreak tcgetsid acct audit auditon
auditctl getaudit getaudit_addr setaudit setaudit_addr getauid setauid clonefileat fclonefileat
fs_snapshot_create fs_snapshot_delete fs_snapshot_list fs_snapshot_mount fs_snapshot_rename fs_snapshot_revert
fileport_makeport fileport_makefd fhopen getfh freadlink fsctl ffsctl fmount statx_np lstatx_np fstatx_np
mkfifox_np mkdirx_np chmodx_np fchmodx_np openx_np accessx_np mkpathat_np mkdtempat_np mkstempsat_np
mkostempsat_np mkstemp_dprotected_np openat_dprotected_np openat_authenticated_np fdscandir fdscandir_b
scandirat scandirat_b setattrlistat removefileat revoke swapon reboot nfssvc quotactl getiopolicy_np rcmd
rcmd_af rresvport rresvport_af bindresvport bindresvport_sa getmntinfo_r_np getipv4sourcefilter
getsourcefilter setipv4sourcefilter setsourcefilter ntp_gettime ntp_adjtime pthread_getugid_np
pthread_setugid_np ether_hostton ether_ntohost ether_line sync_volume_np fsync_volume_np sethostname
setdomainname getgruuid_r getpwuuid_r kext_request opendev processor_assign regwexec regnexec regwnexec
""".split()
HEADER = """\
# What a function we do not have answers when a game calls it: its own way of saying "that failed".
# Every other missing function answers 0. Only functions that hand something back through a pointer, or
# whose "fine" would be a promise (Security), are here; the kinds of answer come from the public headers.
# Made by tools/generate_missing_answers.py.
#
# Columns: function, answer. -1 also sets errno to "function not implemented".
"""


def parameters(signature: str) -> list[str]:
    """The parameter types of `result (first, second, ...)`, cut at the outer commas."""
    found: list[str] = []
    depth = 0
    current = ""
    for letter in signature[signature.index("(") + 1 :]:
        if letter in "([{":
            depth += 1
        elif letter in ")]}":
            if depth == 0:
                break
            depth -= 1
        if letter == "," and depth == 0:
            found.append(current.strip())
            current = ""
        else:
            current += letter
    return [*found, current.strip()] if current.strip() else found


def failing_answer(library: str, signature: str) -> int | None:
    """What a function of this type says when it fails, or None where 0 does no harm."""
    if "(" not in signature:
        return None
    result = re.sub(r"^.*(RETAINED|noreturn)\s+", "", signature[: signature.index("(")].strip())
    gives_back = any(
        "*" in kind and not kind.startswith("const") and "(^" not in kind for kind in parameters(signature)
    )
    return FAILURES.get(result) if gives_back or library in ALWAYS_FAILING else None


def main() -> int:
    """Writes the table from the list named on the command line."""
    if len(sys.argv) != 2:
        print(__doc__)
        return 1
    answers: dict[str, int] = {}
    names: set[str] = set()
    for line in Path(sys.argv[1]).read_text(encoding="utf-8").splitlines():
        library, name, signature = line.split("\t", 2)
        names.add(name)
        answer = failing_answer(library, signature)
        if answer is not None:
            answers[name] = answer
    answers.update((name, -1) for name in REFUSED if name in names)
    rows = "".join(f"{name}\t{answers[name]}\n" for name in sorted(answers))
    TABLE_PATH.write_text(HEADER + rows, encoding="utf-8")
    print(f"{len(answers)} functions say that they failed")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
