"""Supply-chain and script hygiene checks (audit F-30, F-31, F-35, F-61, F-62).

Static checks on the workflows, the Gradle wrapper, the scrcpy build script and patch, plus two
behavioural runs that need no network, no device and no build tools:
  - build-scrcpy.sh without meson removes a stale staged helper and exits 0;
  - perf-baseline.sh sizes survives a tree with no build products (it used to die under errexit).

Run: python3 -m unittest discover -s scripts/tests
"""
import os
import re
import shutil
import subprocess
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
SCRIPTS = os.path.dirname(HERE)
ROOT = os.path.dirname(SCRIPTS)
WORKFLOWS = os.path.join(ROOT, ".github", "workflows")


def read(*parts):
    with open(os.path.join(ROOT, *parts), encoding="utf-8") as f:
        return f.read()


def uses_lines(text):
    return [m.group(1) for m in re.finditer(r"^\s*(?:-\s+)?uses:\s*(.+?)\s*$", text, re.M)]


class WorkflowPinning(unittest.TestCase):
    def workflow_files(self):
        names = sorted(n for n in os.listdir(WORKFLOWS) if n.endswith((".yml", ".yaml")))
        self.assertTrue(names)
        return names

    def test_every_action_is_pinned_to_a_full_commit(self):
        pinned = re.compile(r"^[A-Za-z0-9_.-]+/[A-Za-z0-9_./-]+@[0-9a-f]{40} # \S+$")
        for name in self.workflow_files():
            refs = uses_lines(read(".github", "workflows", name))
            self.assertTrue(refs, name)
            for ref in refs:
                self.assertRegex(ref, pinned, f"{name}: {ref}")

    def test_release_restores_no_build_cache(self):
        release = read(".github", "workflows", "release.yml")
        self.assertNotIn("rust-cache", release)
        self.assertIn("cache-disabled: true", release)

    def test_releases_come_only_from_main(self):
        release = read(".github", "workflows", "release.yml")
        # Released on pushes to main; a pushed tag never starts a release.
        self.assertNotRegex(release, r"(?m)^\s+tags:", "release.yml must not trigger on tags")
        self.assertRegex(release, r"push:\n\s+branches: \[main\]")
        self.assertIn("git merge-base --is-ancestor HEAD origin/main", release)
        self.assertIn('if [ "$GITHUB_REF" != "refs/heads/main" ]; then publish=false; fi', release)

        def job(name):
            block = re.search(rf"^  {name}:\n(.*?)(?=^  \S|\Z)", release, re.M | re.S)
            self.assertIsNotNone(block, name)
            return block.group(1)

        for name, needs in (("android", "version"), ("scrcpy", "version"), ("macos", "version, scrcpy")):
            self.assertIn(f"needs: [{needs}]", job(name), name)
            self.assertNotIn("contents: write", job(name), name)
        # It collects every artifact; these are parts of the Mac app, not downloads.
        self.assertIn("rm -f scrcpy-*.tar", job("publish"))
        self.assertIn("build-scrcpy.sh --standalone", job("scrcpy"))
        publish = job("publish")
        self.assertIn("if: needs.version.outputs.publish == 'true'", publish)
        self.assertIn("contents: write", publish)
        self.assertRegex(release, r"(?m)^permissions:\n  contents: read")

    def test_rust_toolchain_is_explicit(self):
        for name in self.workflow_files():
            text = read(".github", "workflows", name)
            if "dtolnay/rust-toolchain@" in text:
                self.assertIn("toolchain: stable", text, name)


class GradleWrapper(unittest.TestCase):
    def test_distribution_checksum_is_pinned(self):
        props = read("android", "gradle", "wrapper", "gradle-wrapper.properties")
        self.assertRegex(props, r"(?m)^distributionSha256Sum=[0-9a-f]{64}$")
        self.assertRegex(props, r"(?m)^distributionUrl=https\\://services\.gradle\.org/")


class ScrcpyBuild(unittest.TestCase):
    def test_source_and_server_are_pinned(self):
        script = read("scripts", "build-scrcpy.sh")
        self.assertRegex(script, r'(?m)^COMMIT="[0-9a-f]{40}"$')
        self.assertRegex(script, r'(?m)^SERVER_SHA256="[0-9a-f]{64}"$')
        self.assertNotIn("describe --tags", script)
        self.assertIn('rev-parse HEAD', script)

    def test_rotation_patch_is_event_driven(self):
        patch = read("scripts", "scrcpy-runtime-rotation.patch")
        added = "\n".join(l[1:] for l in patch.splitlines() if l.startswith("+") and not l.startswith("+++"))
        removed = [l for l in patch.splitlines() if l.startswith("-") and not l.startswith("---")]
        self.assertNotIn("SDL_WaitEventTimeout", added)
        self.assertEqual(removed, [], "upstream SDL_WaitEvent loop must stay untouched")
        self.assertIn("FD_CLOEXEC", added)
        self.assertIn("__attribute__((constructor))", added)
        self.assertIn("SC_EVENT_ROTATE", added)

    def test_double_click_patch_only_reports(self):
        patch = read("scripts", "scrcpy-double-click.patch")
        added = [l[1:] for l in patch.splitlines() if l.startswith("+") and not l.startswith("+++")]
        removed = [l for l in patch.splitlines() if l.startswith("-") and not l.startswith("---")]
        self.assertEqual(removed, [], "the click itself must still reach the phone")
        code = " ".join(" ".join(l.split("//")[0] for l in added).split())
        # A pipe is fully buffered: without the flush the app hears of it when scrcpy ends.
        self.assertIn('LOGI("Conduit: double click"); fflush(stdout);', code)
        # Not a drag, a long press, a simulated finger or a captured mouse.
        for condition in ("event->button == SDL_BUTTON_LEFT && event->clicks == 2",
                          "event->timestamp - press.timestamp < SDL_MS_TO_NS(300)",
                          "SDL_fabsf(event->x - press.x) < 8 && SDL_fabsf(event->y - press.y) < 8",
                          "!use_finger && !im->mp->relative_mode"):
            self.assertIn(condition, code)
        self.assertFalse([l for l in added if "return" in l and not l.lstrip().startswith("//")])
        self.assertIn('"$ROOT/scripts/scrcpy-double-click.patch"', read("scripts", "build-scrcpy.sh"))
        self.assertIn('doubleClickMarker = "Conduit: double click"',
                      read("macos", "Conduit", "Helpers", "DoubleTap.swift"))

    def test_each_session_has_its_own_server_file(self):
        """Two streams starting together (picture and sound) shared one file on the phone: the first
        deletes it once it runs, so the second could not load it ("Server connection failed")."""
        patch = read("scripts", "scrcpy-session-server.patch")
        added = "\n".join(l[1:] for l in patch.splitlines() if l.startswith("+") and not l.startswith("+++"))
        self.assertIn('"/data/local/tmp/conduit-scrcpy-%08x.jar"', added)
        self.assertNotIn("/data/local/tmp/scrcpy-server.jar", added)
        # The same number names the file that is copied and the one that is started.
        self.assertEqual(added.count("params->scid"), 2)
        self.assertIn('"$ROOT/scripts/scrcpy-session-server.patch"', read("scripts", "build-scrcpy.sh"))
        # A session closed before its server ran leaves its file; the Mac app sweeps those by the same name.
        self.assertIn("find /data/local/tmp -maxdepth 1 -name 'conduit-scrcpy-*.jar' -cmin +5 -delete",
                      read("macos", "Conduit", "Helpers", "LaunchSpacing.swift"))
        # The Linux app names it the same way.
        self.assertIn('format!("/data/local/tmp/conduit-scrcpy-{}.jar", self.hex())',
                      read("linux", "crates", "conduit-adb", "src", "mirror_server.rs"))

    def test_two_sessions_never_draw_the_same_number(self):
        """scrcpy seeds its number with the clock alone. Picture and sound start within microseconds, drew the
        same one in 3 of 7 starts, and then each took the other's connection."""
        patch = read("scripts", "scrcpy-session-server.patch")
        body = patch.split("+++ b/app/src/scrcpy.c", 1)[-1]
        self.assertIn("+#include <sys/random.h>", body)
        self.assertIn("getentropy(&scid, sizeof(scid))", body)

    def test_missing_build_tools_remove_a_stale_helper(self):
        with tempfile.TemporaryDirectory() as tmp:
            os.makedirs(os.path.join(tmp, "scripts"))
            shutil.copy(os.path.join(SCRIPTS, "build-scrcpy.sh"), os.path.join(tmp, "scripts"))
            stale = os.path.join(tmp, "macos", ".build", "scrcpy")
            os.makedirs(stale)
            with open(os.path.join(stale, "scrcpy-conduit"), "w") as f:
                f.write("stale")
            env = {"PATH": "/usr/bin:/bin", "HOME": tmp}
            if shutil.which("meson", path=env["PATH"]):
                self.skipTest("meson is on the minimal PATH")
            r = subprocess.run(["/bin/bash", os.path.join(tmp, "scripts", "build-scrcpy.sh")],
                               env=env, capture_output=True, text=True, timeout=60)
            self.assertEqual(r.returncode, 0, r.stderr)
            self.assertFalse(os.path.exists(stale))
            self.assertIn("using Homebrew scrcpy", r.stderr)


class Scripts(unittest.TestCase):
    def test_run_macos_kills_only_this_checkout(self):
        code = [l for l in read("scripts", "run-macos.sh").splitlines() if not l.lstrip().startswith("#")]
        self.assertFalse([l for l in code if "pkill -f" in l or "pgrep -f" in l])

    def test_perf_baseline_header_is_honest(self):
        header = read("scripts", "probes", "perf-baseline.sh")[:1200]
        self.assertNotIn("Read-only probes", header)
        self.assertIn("NOT read-only", header)

    def test_perf_baseline_never_writes_raw_dumpsys(self):
        script = read("scripts", "probes", "perf-baseline.sh")
        self.assertNotIn("-raw.txt", script)

    def test_picture_delay_patch_measures_like_the_linux_app(self):
        """The C code of the patch, run against the cases of `LinkMonitor` in the Linux app."""
        patch = read("scripts", "scrcpy-picture-delay.patch")
        self.assertIn('"$ROOT/scripts/scrcpy-picture-delay.patch"', read("scripts", "build-scrcpy.sh"))
        added = "\n".join(line[1:] for line in patch.splitlines() if line.startswith("+") and not line.startswith("+++"))
        self.assertRegex(added, r'LOGI\("Conduit: pictures %" PRIi64 " ms late", late\);\s+fflush\(stdout\);')
        self.assertIn('getenv("CONDUIT_PICTURE_DELAY")', added)
        meter = added.split("struct sc_picture_delay {", 1)[1].split("// Conduit: end of the picture delay", 1)[0]
        program = ("#include <stdbool.h>\n#include <stdint.h>\n#include <stdio.h>\n"
                   "struct sc_picture_delay {" + meter + r"""
static int64_t clock_us = 7000000;
// 60 pictures a second; the device's clock is 5 s behind
static int64_t second(struct sc_picture_delay *d, int64_t late_us) {
    int64_t out = -1;
    for (int i = 0; i < 61; ++i) {
        int64_t r = sc_picture_delay_add(d, clock_us + late_us, clock_us - 5000000);
        if (r >= 0) out = r;
        clock_us += 16667;
    }
    return out;
}
int main(void) {
    struct sc_picture_delay d = {0};
    printf("%d ", (int) second(&d, 0));
    second(&d, 200000);
    printf("%d ", (int) second(&d, 200000));
    second(&d, 0);
    printf("%d ", (int) second(&d, 0));
    clock_us += 60000000; // nothing moved for a minute
    printf("%d ", (int) second(&d, 0));
    d.last += 10000000; // another capture clock
    printf("%d ", (int) second(&d, 50000));
    // Slower for good is the new normal after half a minute
    for (int i = 0; i < 40; ++i) second(&d, 90000);
    printf("%d\n", (int) second(&d, 90000));
}
""")
        with tempfile.TemporaryDirectory() as tmp:
            source, binary = os.path.join(tmp, "delay.c"), os.path.join(tmp, "delay")
            with open(source, "w") as f:
                f.write(program)
            subprocess.run(["cc", "-std=c11", "-Wall", "-Werror", "-o", binary, source], check=True, timeout=60)
            out = subprocess.run([binary], capture_output=True, text=True, timeout=10).stdout.split()
        self.assertEqual(out, ["0", "200", "0", "0", "0", "0"])

    def test_game_mode_patch_gives_everything_back(self):
        patch = read("scripts", "scrcpy-game-mode.patch")
        script = read("scripts", "build-scrcpy.sh")
        self.assertGreater(script.index('"$ROOT/scripts/scrcpy-game-mode.patch"'), script.index('"$ROOT/scripts/scrcpy-screen-power.patch"'))
        added = "\n".join(l[1:] for l in patch.splitlines() if l.startswith("+") and not l.startswith("+++"))
        # What the app looks for in the client, and waits for.
        self.assertRegex(added, r'LOGI\("Conduit: game mode %s".*\);\s+fflush\(stdout\);')
        # Signals that do nothing in a client that does not know them.
        for signal in ("SIGINFO", "SIGWINCH"):
            self.assertIn(f"sigaction({signal}, &sa, NULL);", added)
        # Without a keyboard of that kind the phone may refuse the mouse, which ends scrcpy.
        self.assertIn("im->kp && im->kp->hid", added)
        # Whatever is kept when it goes on comes back when it goes off.
        on, off = added.split("} else if (!on && is_on) {")
        for kept in re.findall(r"sc_game_mode\.(\w+) = (?!NULL)", on):
            self.assertRegex(off, rf"= sc_game_mode\.{kept};", kept)
        self.assertIn("SC_CONTROL_MSG_TYPE_UHID_DESTROY", off)
        # Nothing stays down on the phone.
        self.assertIn("sc_input_manager_release_buttons(im);", on)
        self.assertIn("sc_input_manager_release_keys(im);", off)

    def test_perf_baseline_sizes_survives_an_empty_tree(self):
        with tempfile.TemporaryDirectory() as tmp:
            probes = os.path.join(tmp, "scripts", "probes")
            os.makedirs(probes)
            shutil.copy(os.path.join(SCRIPTS, "probes", "perf-baseline.sh"), probes)
            with open(os.path.join(tmp, "Cargo.toml"), "w") as f:
                f.write("[workspace]\n")
            out = os.path.join(tmp, "out")
            env = {"PATH": "/usr/bin:/bin:/usr/sbin:/sbin", "HOME": tmp, "OUT": out,
                   "CONDUIT_ADB": os.path.join(tmp, "no-adb")}
            r = subprocess.run(["/bin/bash", os.path.join(probes, "perf-baseline.sh"), "sizes"],
                               env=env, capture_output=True, text=True, timeout=60)
            self.assertEqual(r.returncode, 0, r.stderr)
            self.assertTrue(os.path.isfile(os.path.join(out, "sizes.txt")))


if __name__ == "__main__":
    unittest.main()
