// RUSTCRAFT launcher main process: creates the window, receives page commands, spawns gl-demo.exe
const { app, BrowserWindow, ipcMain } = require('electron');
const path = require('path');
const fs = require('fs');
const { spawn } = require('child_process');

const ROOT = path.resolve(__dirname, '..');
const EXE_RELEASE = path.join(ROOT, 'gl-demo', 'target', 'release', 'gl-demo.exe');
const EXE_DEBUG = path.join(ROOT, 'gl-demo', 'target', 'debug', 'gl-demo.exe');

let win = null;
let child = null;

function findExe() {
  if (fs.existsSync(EXE_RELEASE)) return EXE_RELEASE;
  if (fs.existsSync(EXE_DEBUG)) return EXE_DEBUG;
  return null;
}

function buildArgs(opts) {
  const args = [];
  if (opts.mode === 'bench') {
    args.push('--bench', String(opts.benchSeconds || 8));
  }
  if (!opts.cull) args.push('--no-cull');
  if (opts.seedMode === 'fixed' && Number.isFinite(Number(opts.seed))) {
    args.push('--seed', String(Number(opts.seed)));
  }
  return args;
}

function send(channel, payload) {
  if (win && !win.isDestroyed()) win.webContents.send(channel, payload);
}

ipcMain.handle('info', () => {
  const exe = findExe();
  let out = { exe, exists: !!exe, debug: exe === EXE_DEBUG };
  try {
    // (reserved) could read the seed here so the page can show info like "last seed used"
    out.seedFile = null;
  } catch (e) { /* ignore */ }
  return out;
});

ipcMain.handle('launch', (event, opts) => {
  if (child) return { ok: false, error: 'A game process is already running' };
  const exe = findExe();
  if (!exe) {
    return { ok: false, error: 'gl-demo.exe not found - run cargo build --release in the gl-demo directory first' };
  }
  const args = buildArgs(opts);
  // Play mode: detached, so closing the launcher does not stop the game; benchmark: capture stdout and stream it to the page log
  const isBench = opts.mode === 'bench';
  let proc;
  try {
    proc = spawn(exe, args, {
      cwd: path.dirname(exe),
      windowsHide: true,
      detached: true,
      stdio: isBench ? ['ignore', 'pipe', 'pipe'] : 'ignore',
    });
  } catch (err) {
    return { ok: false, error: String(err) };
  }
  child = proc;
  send('event', { type: 'started', pid: proc.pid, args, detached: !isBench });

  if (isBench) {
    const stream = (buf) => {
      const text = buf.toString('utf8');
      for (const line of text.split(/\r?\n/)) {
        if (line.trim()) send('log', line);
      }
    };
    proc.stdout.on('data', stream);
    proc.stderr.on('data', stream);
  } else {
    // Run detached without capturing output, so closing the launcher does not break a pipe the game uses
    proc.unref();
  }
  proc.on('error', (err) => {
    send('log', 'Launch failed: ' + String(err));
    send('event', { type: 'exit', code: -1 });
    child = null;
  });
  proc.on('exit', (code) => {
    send('event', { type: 'exit', code });
    child = null;
  });
  return { ok: true, pid: proc.pid, args, exe, detached: !isBench };
});

ipcMain.handle('stop', () => {
  if (!child) return { ok: true, stopped: false };
  child.kill();
  return { ok: true, stopped: true };
});

ipcMain.handle('quit', () => {
  app.quit();
  return { ok: true };
});

function createWindow() {
  win = new BrowserWindow({
    width: 640,
    height: 780,
    resizable: true,
    title: 'RUSTCRAFT Launcher',
    backgroundColor: '#15171c',
    autoHideMenuBar: true,
    webPreferences: {
      nodeIntegration: true,
      contextIsolation: false,
    },
  });
  win.setMenuBarVisibility(false);
  win.loadFile(path.join(__dirname, 'index.html'));
}

// Debug: --snapshot=<png> captures the page after rendering and exits
const snapArg = process.argv.find((a) => a.startsWith('--snapshot='));
// Debug: --test-launch auto-clicks "Launch" then takes a snapshot; --test-bench launches in benchmark mode
const testLaunch = process.argv.includes('--test-launch') || process.argv.includes('--test-bench');
const testBench = process.argv.includes('--test-bench');

app.whenReady().then(() => {
  createWindow();
  win.webContents.once('did-finish-load', () => {
    if (testLaunch) {
      setTimeout(() => {
        const prelude = testBench
          ? "document.querySelector('input[name=mode][value=bench]').checked = true;" +
            "document.getElementById('benchSeconds').disabled = false;" +
            "document.getElementById('benchSeconds').value = 5;"
          : '';
        win.webContents.executeJavaScript(
          prelude + "document.getElementById('launchBtn').click(); 'clicked'"
        ).then((r) => console.log('auto click:', r)).catch((e) => console.log('auto click err:', String(e)));
      }, 800);
    }
    if (snapArg) {
      const out = snapArg.slice('--snapshot='.length);
      const delay = testBench ? 22000 : testLaunch ? 5000 : 1500;
      setTimeout(async () => {
        try {
          const img = await win.webContents.capturePage();
          fs.writeFileSync(out, img.toPNG());
          console.log('snapshot saved:', out);
        } catch (e) {
          console.log('snapshot failed:', String(e));
        }
        app.quit();
      }, delay);
    }
  });
});

app.on('window-all-closed', () => app.quit());
