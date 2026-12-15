#!/usr/bin/env python3
"""Check reviewed direct-dependency contracts using Cargo's manifest parser."""

import json
import subprocess
import sys
from collections import defaultdict
from pathlib import Path


MANIFESTS = (
    "Cargo.toml",
    "rustman-core/Cargo.toml",
    "rustman-storage/Cargo.toml",
    "rustman-iot/Cargo.toml",
)
PROVIDER_DEPENDENCIES = {"rustls", "tokio-rustls", "reqwest", "rumqttc", "turso"}


def is_ui_dependency(name):
    return name == "gpui" or name.startswith(("gpui-", "gpui_"))


def inventory(metadata):
    requirements = defaultdict(lambda: defaultdict(set))
    providers = {}
    for manifest, workspace in metadata.items():
        members = set(workspace["workspace_members"])
        for package in workspace["packages"]:
            if package["id"] not in members:
                continue
            for dependency in package["dependencies"]:
                if not (dependency.get("source") or "").startswith("registry+"):
                    continue
                name = dependency["name"]
                requirements[name][manifest].add(dependency["req"])
                if name in PROVIDER_DEPENDENCIES:
                    key = "|".join((
                        manifest, package["name"], name,
                        dependency.get("kind") or "normal",
                        dependency.get("target") or "*",
                    ))
                    contract = {
                        "default_features": dependency["uses_default_features"],
                        "features": sorted(dependency["features"]),
                    }
                    if key in providers and providers[key] != contract:
                        raise ValueError("Conflicting aliased provider declarations: " + key)
                    providers[key] = contract
    return {
        name: {manifest: sorted(values) for manifest, values in sorted(scopes.items())}
        for name, scopes in sorted(requirements.items())
    }, dict(sorted(providers.items()))


def violations(metadata, policy):
    if policy.get("version") != 1:
        return ["Unsupported dependency contract version"]
    requirements, providers = inventory(metadata)
    errors = []
    for manifest, workspace in metadata.items():
        members = set(workspace["workspace_members"])
        for package in workspace["packages"]:
            if package["id"] not in members or (
                manifest == "Cargo.toml" and package["name"] == "rustman"
            ):
                continue
            for dependency in package["dependencies"]:
                if is_ui_dependency(dependency["name"]):
                    errors.append("UI dependency outside desktop: {} -> {}".format(
                        package["name"], dependency["name"]))
                if dependency.get("kind") == "dev":
                    continue
                owner, target = package["name"], dependency["name"]
                if owner == "rustman-iot-application" and target not in {
                    "rustman-iot-api", "serde", "serde_json",
                }:
                    errors.append("Industrial policy dependency outside contract: " + target)
                if owner == "rustman-iot-simulator" and target.startswith("rustman-") and target not in {
                    "rustman-iot-api", "rustman-iot-application",
                }:
                    errors.append("Simulation host must not import adapters: " + target)
    nonuniform = {}
    for name, scopes in requirements.items():
        versions = {value for values in scopes.values() for value in values}
        exact = {value for value in versions if value.startswith("=")}
        if len(exact) > 1:
            errors.append("Conflicting exact dependency pins: {} {}".format(name, sorted(exact)))
        if len(versions) > 1:
            nonuniform[name] = scopes
    accepted = policy["accepted_requirement_matrix"]
    for name in sorted(set(nonuniform) | set(accepted)):
        if nonuniform.get(name) != accepted.get(name):
            errors.append("Unreviewed requirement matrix: {}: {}".format(name, nonuniform.get(name)))
    expected_providers = policy["provider_features"]
    for key in sorted(set(providers) | set(expected_providers)):
        if providers.get(key) != expected_providers.get(key):
            errors.append("Unreviewed provider feature contract: {}: {}".format(key, providers.get(key)))
    return errors


def main():
    root = Path(__file__).resolve().parents[2]
    policy_path = Path(__file__).with_name("dependency-contracts.json")
    try:
        metadata = {
            manifest: json.loads(subprocess.check_output(
                ["cargo", "metadata", "--manifest-path", manifest, "--locked",
                 "--offline", "--no-deps", "--format-version", "1"],
                cwd=root, text=True,
            ))
            for manifest in MANIFESTS
        }
        policy = json.loads(policy_path.read_text())
        errors = violations(metadata, policy)
    except (OSError, ValueError, KeyError, subprocess.CalledProcessError) as error:
        print("Dependency contract audit failed: " + str(error), file=sys.stderr)
        return 1
    if errors:
        print("\n".join(errors), file=sys.stderr)
        return 1
    print("Dependency contracts passed for four locked workspaces ({} reviewed range differences).".format(
        len(policy["accepted_requirement_matrix"])))
    return 0


if __name__ == "__main__":
    sys.exit(main())
