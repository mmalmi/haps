#!/bin/sh
set -eu
: "${IRIS_NATIVE_RELEASE_GATE:?Set IRIS_NATIVE_RELEASE_GATE to the approved Iris Apps native-release-gate.mjs}"
publisher=$(node --input-type=module -e "import { owner } from './src/lib/site-links.ts'; console.log(owner)")
test "$("${HTREE_BIN:-htree}" user | awk 'NR==1 {print $1}')" = "$publisher"

pnpm run test
pnpm run build
node "$IRIS_NATIVE_RELEASE_GATE" --dist dist --tree appstore --entry / --entry /publish/index.html --unencrypted
wrangler deploy --config wrangler.jsonc
