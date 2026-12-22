// Endless status pulses (version dots, the connected ring) are drawn ~12 times
// a second from one timer. As CSS animations they made WebView2 redraw at the
// screen's refresh rate (300/s on a fast monitor) for a few 6px dots.
// The timer stops while the window is unfocused or hidden; .idle on <html>
// pauses the remaining (short-lived) CSS loops then too.
(() => {
    const FPS = 12;
    const DOTS = '.vc-dot.up-to-date, .rbx-version.match .rbx-version-dot, .rbx-version.mismatch .rbx-version-dot';
    const RING = '.status-dot.connected';

    const bezier = (x1, y1, x2, y2) => {
        const at = (a, b, t) => ((1 - 3 * b + 3 * a) * t + (3 * b - 6 * a)) * t * t + 3 * a * t;
        return (x) => {
            let t = x;
            for (let i = 0; i < 6; i++) {
                const dx = ((3 * (1 - 3 * x2 + 3 * x1)) * t + 2 * (3 * x2 - 6 * x1)) * t + 3 * x1;
                if (Math.abs(dx) < 1e-6) break;
                t = Math.min(1, Math.max(0, t - (at(x1, x2, t) - x) / dx));
            }
            return at(y1, y2, t);
        };
    };
    const ease = bezier(0.25, 0.1, 0.25, 1);
    const easeOut = bezier(0.16, 1, 0.3, 1);

    const tick = () => {
        const s = performance.now() / 1000;
        const dots = document.querySelectorAll(DOTS);
        if (dots.length) {
            const p = (s % 3) / 1.5;
            const g = ease(p <= 1 ? p : 2 - p).toFixed(3);
            dots.forEach((el) => el.style.setProperty('--pulse', g));
        }
        const rings = document.querySelectorAll(RING);
        if (rings.length) {
            const r = easeOut((s % 2.4) / 2.4).toFixed(3);
            rings.forEach((el) => el.style.setProperty('--ring', r));
        }
    };

    let timer = null;
    const sync = () => {
        const idle = document.hidden || !document.hasFocus();
        document.documentElement.classList.toggle('idle', idle);
        if (idle && timer) {
            clearInterval(timer);
            timer = null;
        } else if (!idle && !timer) {
            timer = setInterval(tick, 1000 / FPS);
            tick();
        }
    };
    window.addEventListener('focus', sync);
    window.addEventListener('blur', sync);
    document.addEventListener('visibilitychange', sync);
    sync();
})();
