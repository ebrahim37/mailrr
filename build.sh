#!/bin/sh
# usage: ./build.sh [--x86] [--arm] [--container] [--publish] [--test]   (both architectures when neither is given)
#
# --test lints the server and runs its tests, before anything else is built
# on its own it builds nothing more
#
# --container also builds the image localhost/mailrr, one name covering every architecture
#
# --publish also pushes that image to ghcr.io/<owner>/mailrr:latest, the owner being the token's GitHub user
# it logs in with ghcr.token, a classic GitHub token with only write:packages, which git ignores
#
# backend/objects/ is the cache: the Rust toolchain (rustup/) and crates (cargo/), shared, compiled
# code per architecture (target-x86/, target-arm/) and the web packages (npm/)
# image/ is what goes into the image
set -eu
cd "$(dirname "$0")"

archs='' container='' publish='' test=''
for a in "$@"; do
	case $a in
	--x86 | --arm) archs="$archs ${a#--}" ;;
	--container) container=1 ;;
	--publish) container=1 publish=1 ;;
	--test) test=1 ;;
	*) echo "usage: ./build.sh [--x86] [--arm] [--container] [--publish] [--test]" >&2; exit 2 ;;
	esac
done

# runs a script in the image for an architecture, with the Rust target as $1, and sets t and oci
cross() {
	case $1 in
	x86) t=x86_64-unknown-linux-musl oci=amd64 tag=0.2.5@sha256:48da142669b71e8a4ef9f01eec80358dd9c8b174732dd672155041fe4a0f9c2d ;;
	arm) t=aarch64-unknown-linux-musl oci=arm64 tag=0.2.5@sha256:53a761857a806b4f73b209a15bf71eacc38a82d5a02e05b166300c4794d7ad83 ;;
	esac
	podman run --rm -v "$PWD/backend:/src:ro" -v "$PWD/backend/objects:/objects" -w /src \
		-e RUSTUP_HOME=/objects/rustup -e CARGO_HOME=/objects/cargo -e CARGO_TARGET_DIR="/objects/target-$1" \
		"ghcr.io/cross-rs/$t:$tag" sh -euc '
		export PATH=/objects/cargo/bin:$PATH
		# the C compiler links too: the arm image'"'"'s default linker is a wrapper for Rust < 1.48
		eval "export CARGO_TARGET_$(echo "$1" | tr a-z- A-Z_)_LINKER=\$CC_$(echo "$1" | tr - _)"
		command -v rustup >/dev/null || curl -sSf https://sh.rustup.rs | sh -s -- -y -q --no-modify-path --profile minimal
		rustup -q target add "$1"
		'"$2" cross "$t"
		# cross is only the name shown in errors ($0), the target is $1
}

if [ "$publish" ]; then
	[ -s ghcr.token ] || { echo "--publish needs ghcr.token, a GitHub token with write:packages" >&2; exit 1; }
	token=$(tr -d '[:space:]' <ghcr.token)
	# the header goes through stdin so the token stays out of the process list
	owner=$(printf 'Authorization: Bearer %s\n' "$token" | curl -fsS -H @- https://api.github.com/user |
		grep -o '"login": *"[^"]*"' | head -n 1 | cut -d '"' -f 4 | tr A-Z a-z)
	[ "$owner" ] || { echo "GitHub did not accept ghcr.token" >&2; exit 1; }
	printf %s "$token" | podman login ghcr.io -u "$owner" --password-stdin
fi

mkdir -p backend/objects
[ -f backend/objects/.gitignore ] || echo '*' > backend/objects/.gitignore
if [ "$test" ]; then
	cross x86 '
		rustup -q component add clippy
		cargo clippy --locked --all-targets --target "$1" -- -D warnings
		cargo test --locked --target "$1"'
	[ "$archs$container" ] || exit 0
fi

image=backend/objects/image
rm -rf "$image"
platforms=''
for arch in ${archs:-x86 arm}; do
	cross "$arch" 'cargo build --release --locked --target "$1"'
	platforms="$platforms${platforms:+,}linux/$oci"
	[ -z "$container" ] || install -D "backend/objects/target-$arch/$t/release/mailrr" "$image/$oci/mailrr"
done

if [ "$container" ]; then
	mkdir "$image/empty"
	podman run --rm -v "$PWD/frontend:/web:O" -v /web/node_modules -v "$PWD/backend/objects:/objects" -w /web \
		-e CI=1 -e npm_config_cache=/objects/npm docker.io/library/node:26-slim sh -euc '
		npm ci --ignore-scripts --no-audit --no-fund
		npm run build -- --outDir /objects/image/app/frontend'
	# --manifest adds to the old list instead of replacing it
	podman manifest rm localhost/mailrr >/dev/null 2>&1 || podman untag localhost/mailrr 2>/dev/null || true
	podman build --platform "$platforms" --manifest localhost/mailrr -f Containerfile "$image"
fi

[ -z "$publish" ] || podman manifest push --all localhost/mailrr "docker://ghcr.io/$owner/mailrr:latest"
