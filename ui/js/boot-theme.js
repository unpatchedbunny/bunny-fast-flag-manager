// Bunny Fast Flag Manager UI: apply Light Mode before first paint (the app is black & white only).

(function () {
    try {
        if (localStorage.getItem("ffm_light") === "1") {
            document.body.classList.add("light-theme");
        }
    } catch (e) {}
})();

// A stylesheet whose request failed (the local server refused the connection
// while the app was starting) would leave part of the UI unstyled: fetch it
// again, in the same place in the cascade. Runs first in <body>, when every
// stylesheet in <head> has loaded or failed, and under the loading screen.
(function () {
    function retry(link, left) {
        var again = link.cloneNode();
        again.href = link.getAttribute("href").split("?")[0] + "?retry=" + Date.now();
        again.onload = function () {
            link.remove();
        };
        again.onerror = function () {
            again.remove();
            if (left > 1) setTimeout(function () { retry(link, left - 1); }, 250);
        };
        link.after(again);
    }
    // A failed load leaves no sheet, or an empty one (every file here has rules).
    function failed(link) {
        try {
            return !link.sheet || !link.sheet.cssRules.length;
        } catch (e) {
            return false;
        }
    }
    try {
        document.querySelectorAll('link[rel="stylesheet"]').forEach(function (l) {
            if (failed(l)) retry(l, 3);
        });
    } catch (e) {}
})();
