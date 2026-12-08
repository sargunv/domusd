#!/usr/bin/env python3
"""Archive, sign, and upload an iOS build of domusd to App Store Connect (TestFlight).

Signs automatically with the App Store Connect API key from fnox
(`-allowProvisioningUpdates`), so no certificates or provisioning profiles are
kept anywhere: Xcode creates and fetches them through the key.
"""

from __future__ import annotations

import argparse
import os
import plistlib
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
IOS_APP = ROOT / "mobile" / "ios"


REDACTED_FLAGS = {
    "-authenticationKeyPath",
    "-authenticationKeyID",
    "-authenticationKeyIssuerID",
}


def format_cmd_for_log(cmd: list[str]) -> str:
    out: list[str] = []
    redact_next = False
    for part in cmd:
        if redact_next:
            out.append("<redacted>")
            redact_next = False
        elif part in REDACTED_FLAGS:
            out.append(part)
            redact_next = True
        elif part.startswith("DEVELOPMENT_TEAM="):
            out.append("DEVELOPMENT_TEAM=<redacted>")
        else:
            out.append(part)
    return " ".join(out)


def run(
    cmd: list[str],
    *,
    cwd: Path = ROOT,
    env: dict[str, str] | None = None,
    redact_values: tuple[str, ...] = (),
) -> None:
    redacted = format_cmd_for_log(cmd)
    print(f"+ {redacted}", flush=True)
    if not redact_values:
        result = subprocess.run(cmd, cwd=cwd, env=env, check=False)
        if result.returncode != 0:
            raise SystemExit(
                f"Command failed (exit {result.returncode}): {redacted}"
            )
        return

    with subprocess.Popen(
        cmd,
        cwd=cwd,
        env=env,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
        errors="replace",
    ) as proc:
        assert proc.stdout is not None
        for line in proc.stdout:
            for secret in redact_values:
                if secret:
                    line = line.replace(secret, "<redacted>")
            sys.stdout.write(line)
            sys.stdout.flush()
        rc = proc.wait()
    if rc != 0:
        raise SystemExit(f"Command failed (exit {rc}): {redacted}")


def capture(cmd: list[str], *, cwd: Path = ROOT) -> str:
    return subprocess.check_output(cmd, cwd=cwd, text=True).strip()


def fnox_get(name: str) -> str:
    value = capture(["fnox", "get", name], cwd=ROOT)
    if not value:
        raise SystemExit(f"fnox secret {name} is empty")
    return value


def resolve_version(explicit: str | None) -> str:
    if explicit:
        version = explicit.removeprefix("ios-v").removeprefix("v")
    else:
        try:
            tag = capture(
                [
                    "git",
                    "describe",
                    "--tags",
                    "--exact-match",
                    "--match",
                    "ios-v*",
                ],
                cwd=ROOT,
            )
            version = tag.removeprefix("ios-v")
        except subprocess.CalledProcessError:
            yml = (IOS_APP / "project.yml").read_text()
            m = re.search(
                r'MARKETING_VERSION:\s*"?([0-9]+\.[0-9]+\.[0-9]+)"?', yml
            )
            if not m:
                raise SystemExit(
                    "Could not find MARKETING_VERSION in mobile/ios/project.yml"
                )
            version = m.group(1)

    if not re.fullmatch(r"\d+\.\d+\.\d+", version):
        raise SystemExit(
            f"iOS marketing version must be MAJOR.MINOR.PATCH (got {version!r})"
        )
    return version


def resolve_build_number(explicit: str | None) -> str:
    if explicit:
        if not explicit.isdigit():
            raise SystemExit(f"Build number must be digits (got {explicit!r})")
        return explicit
    return capture(["git", "rev-list", "--count", "HEAD"], cwd=ROOT)


def main() -> None:
    parser = argparse.ArgumentParser(
        description="Archive, sign, and upload domusd iOS to TestFlight"
    )
    parser.add_argument(
        "--version",
        help="Marketing version (MAJOR.MINOR.PATCH); defaults to ios-v* tag or mobile/ios/project.yml",
    )
    parser.add_argument(
        "--build-number",
        help="Numeric CFBundleVersion; defaults to git commit count",
    )
    parser.add_argument(
        "--dry-run",
        action="store_true",
        help="Archive and export a signed .ipa locally without uploading to App Store Connect",
    )
    parser.add_argument(
        "--output-dir",
        type=Path,
        help="Directory for the .xcarchive and exported .ipa (defaults to a temp dir)",
    )
    args = parser.parse_args()

    if os.uname().sysname != "Darwin":
        raise SystemExit("release:ios must run on macOS with Xcode installed")

    version = resolve_version(args.version)
    build_number = resolve_build_number(args.build_number)
    team_id = fnox_get("APPLE_TEAM_ID")
    key_id = fnox_get("ASC_API_KEY_ID")
    issuer_id = fnox_get("ASC_API_ISSUER_ID")
    api_key = fnox_get("ASC_API_KEY")

    print(
        f"Preparing domusd iOS {version} ({build_number}) [dry_run={args.dry_run}]"
    )

    # The API client is generated from the spec `mise run api-gen` emits, which
    # the release:ios task runs first.
    if shutil.which("xcodegen"):
        run(["xcodegen", "generate", "--quiet"], cwd=IOS_APP)
    elif not (IOS_APP / "Domusd.xcodeproj").exists():
        raise SystemExit(
            "Domusd.xcodeproj is missing and xcodegen was not found; run `mise install` first"
        )

    with tempfile.TemporaryDirectory(
        prefix="domusd-ios-secrets."
    ) as secret_dir:
        secret_path = Path(secret_dir)
        os.chmod(secret_path, 0o700)
        key_file = secret_path / f"AuthKey_{key_id}.p8"
        key_file.write_text(
            api_key if api_key.endswith("\n") else api_key + "\n"
        )
        os.chmod(key_file, 0o600)

        out_dir = (
            args.output_dir.resolve()
            if args.output_dir
            else Path(tempfile.mkdtemp(prefix="domusd-ios-release."))
        )
        out_dir.mkdir(parents=True, exist_ok=True)

        archive_path = out_dir / f"domusd-{version}-{build_number}.xcarchive"
        if archive_path.exists():
            shutil.rmtree(archive_path)

        auth_flags = [
            "-allowProvisioningUpdates",
            "-authenticationKeyPath",
            str(key_file),
            "-authenticationKeyID",
            key_id,
            "-authenticationKeyIssuerID",
            issuer_id,
        ]

        redact = (team_id, key_id, issuer_id, str(key_file))

        run(
            [
                "xcodebuild",
                "archive",
                "-project",
                str(IOS_APP / "Domusd.xcodeproj"),
                "-scheme",
                "Domusd",
                "-configuration",
                "Release",
                "-destination",
                "generic/platform=iOS",
                "-archivePath",
                str(archive_path),
                # The OpenAPI generator runs as a build plugin.
                "-skipPackagePluginValidation",
                *auth_flags,
                f"DEVELOPMENT_TEAM={team_id}",
                f"MARKETING_VERSION={version}",
                f"CURRENT_PROJECT_VERSION={build_number}",
                "CODE_SIGN_STYLE=Automatic",
            ],
            cwd=IOS_APP,
            redact_values=redact,
        )

        export_options_path = secret_path / "ExportOptions.plist"
        export_options_path.write_bytes(
            plistlib.dumps(
                {
                    "method": "app-store-connect",
                    "destination": "export" if args.dry_run else "upload",
                    "teamID": team_id,
                    "signingStyle": "automatic",
                    "manageAppVersionAndBuildNumber": False,
                    "uploadSymbols": True,
                }
            )
        )

        export_path = out_dir / f"domusd-{version}-{build_number}-ipa"
        if export_path.exists():
            shutil.rmtree(export_path)

        run(
            [
                "xcodebuild",
                "-exportArchive",
                "-archivePath",
                str(archive_path),
                "-exportOptionsPlist",
                str(export_options_path),
                "-exportPath",
                str(export_path),
                *auth_flags,
            ],
            cwd=IOS_APP,
            redact_values=redact,
        )

        if args.dry_run:
            print(
                f"Dry run complete: archived & exported signed IPA to {export_path}"
            )
        else:
            print(
                f"Uploaded domusd {version} ({build_number}) to App Store Connect; "
                "TestFlight will notify internal testers once processing finishes."
            )


if __name__ == "__main__":
    main()
