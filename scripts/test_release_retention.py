import unittest
from unittest.mock import patch

import release_retention as r


def row(i, **kwargs):
    return dict(id=i, tag_name=f"v1.0.{i}", published_at=f"2026-01-0{i}T00:00:00Z",
                draft=False, prerelease=False, assets=[]) | kwargs


class Retention(unittest.TestCase):
    def test_published_order_and_exclusions(self):
        rows = [row(3), row(2), row(4, draft=True), row(5, prerelease=True), row(1)]
        self.assertEqual(r.stable(rows), [row(3), row(2), row(1)])

    @patch.object(r.subprocess, "run")
    @patch.object(r, "api", return_value={"id": 4})
    @patch.object(r, "verify")
    @patch.object(r, "releases")
    def test_delete_only_release_ids(self, releases, verify, api, run):
        rows = [row(i) for i in [4, 3, 2, 1]]
        releases.side_effect = [rows, rows, rows[:2] + rows[3:], rows[:2]]
        r.prune(4)
        verify.assert_called_once_with(rows[0])
        self.assertEqual([c.args[0] for c in run.call_args_list], [
            ["gh", "api", "--method", "DELETE", f"repos/{r.REPO}/releases/{i}"]
            for i in [2, 1]])

    @patch.object(r.subprocess, "run")
    @patch.object(r, "releases", return_value=[row(3), row(2), row(1)])
    def test_no_deletion_on_missing_assets_or_stale_event(self, releases, run):
        r.prune()
        for version in [2, 3]:
            with self.assertRaises(ValueError):
                r.prune(version)
        run.assert_not_called()

    @patch.object(r.subprocess, "run")
    @patch.object(r, "verify")
    @patch.object(r, "releases")
    def test_stop_if_newer_release_appears(self, releases, verify, run):
        rows = [row(3), row(2), row(1)]
        releases.side_effect = [rows, [row(4)] + rows]
        with self.assertRaises(ValueError):
            r.prune(3)
        run.assert_not_called()

    @patch.object(r.subprocess, "run")
    @patch.object(r, "verify")
    @patch.object(r, "releases", return_value=[row(2), row(1)])
    def test_two_left_is_a_noop(self, releases, verify, run):
        r.prune(2)
        run.assert_not_called()


    @patch.object(r.subprocess, "run")
    @patch.object(r, "releases")
    def test_bad_checksum_stops_before_delete(self, releases, run):
        name = "GlitchBox-1.0.3-win64.zip"
        release = row(3, assets=[dict(name=n, state="uploaded", size=3)
                                 for n in (name, name+".sha256")])
        releases.return_value = [release, row(2), row(1)]

        def download(cmd, check):
            folder = r.Path(cmd[cmd.index("-D")+1])
            (folder/name).write_bytes(b"zip")
            (folder/(name+".sha256")).write_text("wrong  " + name)
        run.side_effect = download
        with self.assertRaisesRegex(ValueError, "Incorrect SHA"):
            r.prune(3)
        run.assert_called_once()

if __name__ == "__main__":
    unittest.main(buffer=True)
