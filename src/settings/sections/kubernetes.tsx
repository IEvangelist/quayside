import {
  autostartHint,
  clusterHint,
  clusterVersionHint,
  HelmActions,
  helmHint,
  KubeClusterActions,
  KubeClusterLine,
  KubeClusterMetrics,
  KubeClusterSwitch,
  KubeClusterVersion,
  KubectlActions,
  kubectlHint,
  metricsHint,
} from "../../components/KubeCluster";
import { useHelmStatus } from "../../lib/helm";
import { useT } from "../../lib/i18n";
import { useKubeCluster } from "../../lib/kube";
import type { SettingRow, SettingsSection, SettingsGroupId } from "../types";

export const id = "kubernetes";
export const order = 80;
export const group: SettingsGroupId = "developer";
// i18n-ignore: a product name
export const heading = () => "Kubernetes";

export function useSection(): SettingsSection {
  const t = useT();
  const kubeCluster = useKubeCluster({ poll: true });
  const helm = useHelmStatus();
  const addContext = t("settings.kubernetes.context.label", "Add the quayside context to your kubeconfig");
  const autostart = t("settings.kubernetes.autostart.label", "Start the cluster with Quayside");
  const startOnOpen = t("settings.kubernetes.startOnOpen.label", "Start the cluster when I open Kubernetes");
  return {
    id,
    title: heading(),
    rows: [
      {
        id: "kube-cluster",
        label: t("settings.kubernetes.cluster.label", "Quayside's cluster"),
        hint: clusterHint(kubeCluster.data),
        keywords: t("settings.kubernetes.cluster.keywords", "kubernetes k8s k3s k3d cluster local kind minikube wsl distro docker podman kubeconfig helm"),
        preview: () => <KubeClusterLine />,
        render: () => <KubeClusterActions />,
      },
      ...(kubeCluster.data && kubeCluster.data.state !== "notInstalled"
        ? [
            {
              id: "kube-cluster-version",
              label: t("settings.kubernetes.version.label", "Kubernetes version"),
              hint: clusterVersionHint(kubeCluster.data),
              keywords: t("settings.kubernetes.version.keywords", "kubernetes k3s version upgrade end of life support"),
              render: () => <KubeClusterVersion />,
            } satisfies SettingRow,
            {
              id: "kube-cluster-metrics",
              label: t("settings.kubernetes.metrics.label", "Run metrics-server"),
              hint: metricsHint(kubeCluster.data),
              keywords: t("settings.kubernetes.metrics.keywords", "metrics-server cpu memory usage top kubernetes"),
              render: () => <KubeClusterMetrics />,
            } satisfies SettingRow,
            {
              id: "kube-cluster-context",
              label: addContext,
              hint: kubeCluster.data.inKubeconfig
                ? t("settings.kubernetes.context.hint", "kubectl, Helm and your editor reach the cluster as quayside. It's added each time the cluster starts.")
                : t("settings.kubernetes.context.hintNotAdded", "It's added the next time the cluster starts."),
              keywords: t("settings.kubernetes.context.keywords", "kubeconfig context kubectl helm"),
              render: () => <KubeClusterSwitch field="addContext" label={addContext} />,
            } satisfies SettingRow,
            {
              id: "kube-cluster-autostart",
              label: autostart,
              hint: autostartHint(kubeCluster.data),
              keywords: t("settings.kubernetes.autostart.keywords", "kubernetes cluster start automatically startup"),
              render: () => <KubeClusterSwitch field="startWithQuayside" label={autostart} />,
            } satisfies SettingRow,
            {
              id: "kube-cluster-start-on-open",
              label: startOnOpen,
              hint: t(
                "settings.kubernetes.startOnOpen.hint",
                "When the Kubernetes page finds the cluster stopped, Quayside starts it, and the page loads once its API server answers.",
              ),
              keywords: t("settings.kubernetes.startOnOpen.keywords", "kubernetes cluster start open page stopped automatically"),
              render: () => <KubeClusterSwitch field="startOnOpen" label={startOnOpen} />,
            } satisfies SettingRow,
          ]
        : []),
      {
        id: "kubectl",
        label: "kubectl",
        hint: kubectlHint(kubeCluster.data),
        keywords: t("settings.kubernetes.kubectl.keywords", "kubectl kubernetes cli download install"),
        render: () => <KubectlActions />,
      },
      {
        id: "helm",
        // i18n-ignore: a product name
        label: "Helm",
        hint: helmHint(helm.data),
        keywords: t("settings.kubernetes.helm.keywords", "helm charts releases upgrade rollback install download"),
        render: () => <HelmActions />,
      },
    ],
  };
}
