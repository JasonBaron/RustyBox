# Security and reporting

Keep RustyBox on a trusted network. The default Compose port listens on loopback. Configure login before allowing other clients to connect. Use HTTPS or an SSH tunnel for remote access. Xbox FTP sends credentials and game data in clear text. Never expose it to the internet.

Use read-only mounts and a RomM read token for sources. Give write access only to dedicated destinations, configuration and temporary storage. Treat third-party downloads as untrusted. Review the package source, title ID, paths and plan before approving writes. Checksum verification confirms data matches a source. It cannot establish the origin or safety of that source.

## Reporting privately

Use **Security → Report a vulnerability** on the fork if enabled. Otherwise contact the maintainer privately through their GitHub profile to agree on a reporting channel. Do not post vulnerability details in a public issue. Include the build revision, affected workflow, expected behavior and minimal steps using synthetic data. Omit credentials, device IDs, full logs and private files.

## Release checks

The [container workflow](.github/workflows/container.yml) runs [Trivy](scripts/scan-release.sh) on the source tree, Cargo.lock and the local Linux AMD64 image before publication. Scanner errors, missing package results, secret findings, critical vulnerabilities and high vulnerabilities with a listed fix fail the job. High findings without a listed fix remain visible for review. Scanner results depend on the database date and do not certify safety.

The [coverage workflow](.github/workflows/jetrel-coverage.yml) publishes separate Rust and JavaScript LCOV reports for `main` and `develop`. Check the Rust job summary for line coverage. The scheduled SonarQube scan of `main` runs separately from image publication and imports JavaScript and Python coverage for the matching commit. The current SonarQube server has no Rust analyzer.

VirusTotal is a separate, public service. Submit only reviewed public release files. Never submit a live configuration, user logs, game archives or a private repository. Check the SHA-256 of the downloaded file against the report for that exact file.

## Checksum compatibility

Full Xbox readback compares SHA-256. CRC32 and file size are separate,
weaker checks. [Transfer receipts and rollback](docs/transfer-reliability.md#god-title-indexes)
explain the change from v1 receipts.

Two interoperability cases still use SHA-1. Review them separately from
security-sensitive hashes when triaging static analysis.

- RomM may provide only a SHA-1 checksum for file corruption detection.
  RustyBox prefers SHA-256 when supplied and rejects mismatches. Use a
  trusted RomM endpoint and authenticated HTTPS for remote connections.
- [BitTorrent v1](https://www.bittorrent.org/beps/bep_0003.html) defines the
  swarm identifier as the SHA-1 of the exact encoded info dictionary. It
  identifies the swarm. Validate the source independently before installation.
