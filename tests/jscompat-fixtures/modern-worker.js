self.onmessage = () => {
  const nav = self.navigator || {};
  self.postMessage(
    'worker-nav:' + typeof nav.userAgent + ':' + String(nav.hardwareConcurrency)
    + ':' + typeof Headers,
  );
};
