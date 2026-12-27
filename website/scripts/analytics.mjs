// The Google Analytics (GA4) tag for every page, from the GA_MEASUREMENT_ID build variable.
// No ID builds the site without it. Visitors whose browser sends Do Not Track or Global Privacy
// Control never load the tag. GA4's enhanced measurement counts the client-side route changes.
export function analyticsTag(id) {
  if (!id) return "";
  if (!/^G-[A-Z0-9]+$/.test(id)) throw new Error(`GA_MEASUREMENT_ID must look like G-XXXXXXXXXX, got "${id}"`);
  return `<script>
      (function () {
        var n = navigator;
        if (n.globalPrivacyControl || n.doNotTrack === "1" || window.doNotTrack === "1") return;
        window.dataLayer = window.dataLayer || [];
        window.gtag = function () { dataLayer.push(arguments); };
        gtag("js", new Date());
        gtag("config", "${id}");
        var s = document.createElement("script");
        s.async = true;
        s.src = "https://www.googletagmanager.com/gtag/js?id=${id}";
        document.head.appendChild(s);
      })();
    </script>
  `;
}
