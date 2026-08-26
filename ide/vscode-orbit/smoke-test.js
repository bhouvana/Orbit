// Real, standalone verification of extension.ts's actual runtime logic
// (execFile('orbit', [...args, '--json']) + JSON.parse) against a real
// running orbit-core.exe — not a VS Code extension host (unavailable
// non-interactively in this harness), but the exact same child_process
// call the compiled extension makes.
const { execFile } = require('child_process');
const path = require('path');

const orbitExe = path.resolve(__dirname, '..', '..', 'target', 'debug', 'orbit.exe');

function run(args) {
    return new Promise((resolve, reject) => {
        execFile(orbitExe, [...args, '--json'], { timeout: 5000 }, (err, stdout, stderr) => {
            if (err) return reject(new Error(stderr || err.message));
            try {
                resolve(JSON.parse(stdout));
            } catch {
                reject(new Error(`not valid JSON: ${stdout}`));
            }
        });
    });
}

(async () => {
    const status = await run(['status']);
    console.log('status:', JSON.stringify(status));
    if (!status.Status || typeof status.Status.pid !== 'number') {
        throw new Error('status.Status.pid missing — extension.ts would show "unexpected response"');
    }

    const discover = await run(['discover', path.resolve(__dirname, '..', '..')]);
    console.log('discover:', JSON.stringify(discover).slice(0, 200));
    if (!discover.WorkspaceGraph || !Array.isArray(discover.WorkspaceGraph.components)) {
        throw new Error('discover.WorkspaceGraph.components missing');
    }
    const kinds = discover.WorkspaceGraph.components.map((c) => c.kind).join(', ');
    console.log('detected:', kinds);

    console.log('OK: extension.ts runtime logic verified against a real running orbit-core.exe');
})().catch((e) => {
    console.error('FAIL:', e.message);
    process.exit(1);
});
