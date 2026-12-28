import { lazy, Suspense, useEffect, useState } from "react";
import { useOpenPodmanDialog } from "../../lib/podmanOpen";

const PodmanDialogs = lazy(() => import("./Dialogs"));

/** Shows the Podman dialog `openPodmanDialog` asked for. The dialogs load the first time one opens and stay mounted after, so closing animates. */
export function PodmanHost() {
  const opened = useOpenPodmanDialog();
  const [loaded, setLoaded] = useState(false);
  useEffect(() => {
    if (opened) setLoaded(true);
  }, [opened]);
  if (!loaded) return null;
  return (
    <Suspense fallback={null}>
      <PodmanDialogs />
    </Suspense>
  );
}
