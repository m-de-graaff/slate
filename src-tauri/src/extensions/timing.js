// The self-test's timing page: runs the loop a device-driving extension would (a 15 ms timer
// that asks the app something each time) and keeps what it saw. Never part of a release build.
(() => {
  const EVERY = 15;
  const FOR = 10000;
  const rows = [];
  const started = performance.now();
  let last = started;
  const round = (n) => Math.round(n * 10) / 10;
  const timer = setInterval(() => {
    const at = performance.now();
    // gap between ticks, round trip, the app's clock on arrival, this page's clock
    const row = [round(at - last), -1, -1, round(at)];
    last = at;
    rows.push(row);
    if (at - started > FOR) {
      clearInterval(timer);
      setTimeout(() => slate.storage.set("timing", JSON.stringify(rows)), 200);
      return;
    }
    slate.time.now().then((host) => {
      row[1] = round(performance.now() - at);
      row[2] = host;
    });
  }, EVERY);
})();
