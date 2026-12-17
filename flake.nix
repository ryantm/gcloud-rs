{
  description = "gcloud-rs: High-performance Rust rewrite of Google Cloud CLI with byte-for-byte parity verification";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    flake-utils.url = "github:numtide/flake-utils";
  };

  outputs = { self, nixpkgs, flake-utils }:
    flake-utils.lib.eachDefaultSystem (system:
      let
        pkgs = import nixpkgs { inherit system; };
      in
      {
        devShells.default = pkgs.mkShell {
          buildInputs = with pkgs; [
            rustc
            cargo
            clippy
            rustfmt
            pkg-config
            openssl
            sqlite
            google-cloud-sdk
            python3
            git
            gh
          ];

          RUST_BACKTRACE = "1";
          GCLOUD_SDK_ROOT = "${pkgs.google-cloud-sdk}/google-cloud-sdk";
        };

        packages.default = pkgs.rustPlatform.buildRustPackage {
          pname = "gcloud-rs";
          version = "0.1.0";
          src = ./.;
          cargoLock.lockFile = ./Cargo.lock;
          nativeBuildInputs = with pkgs; [ pkg-config ];
          buildInputs = with pkgs; [ openssl sqlite ];
          doCheck = false;
        };
      });
}
