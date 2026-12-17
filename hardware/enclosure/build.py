"""Build the SyncMark enclosure, run the checks and write every output.

    ./run.sh            everything: checks, then exports, drawings and renders into out/
    ./run.sh checks     checks only
    ./run.sh interf     interference check only (fast)
    ./run.sh out        outputs without the (slow) checks; out/checks.md is left as it was
    ./run.sh probe      volume/validity of each body
"""

import sys
import time

import model


def main(argv):
    mode = argv[1] if len(argv) > 1 else "all"
    t0 = time.time()
    bodies = model.assembly()
    print(f"model built in {time.time() - t0:.1f} s")
    if mode == "probe":
        for b in bodies:
            print(f"{b.name:32s} vol={b.shape.volume:9.2f} valid={b.shape.is_valid}")
        return 0
    import checks
    if mode == "interf":
        return 0 if checks.interferences(bodies) else 1
    ok = True
    if mode != "out":
        ok = checks.run_all(bodies)
        if mode == "checks":
            return 0 if ok else 1
    import outputs
    outputs.write_all(bodies, write_report=mode != "out")
    print(f"done in {time.time() - t0:.1f} s")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main(sys.argv))
