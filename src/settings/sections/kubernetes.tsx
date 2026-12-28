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
import { useKubeCluster } from "../../lib/kube";
import type { SettingRow, SettingsSection } from "../types";

export const id = "kubernetes";
export const order = 80;

export function useSection(): SettingsSection {
  const kubeCluster = useKubeCluster();
  const helm = useHelmStatus();
  return {
    id,
    title: "Kubernetes",
    rows: [
      {
        id: "kube-cluster",
        label: "Quayside's cluster",
        hint: clusterHint(kubeCluster.data),
        keywords: "kubernetes k8s k3s k3d cluster local kind minikube wsl distro docker podman kubeconfig helm",
        preview: () => <KubeClusterLine />,
        render: () => <KubeClusterActions />,
      },
      ...(kubeCluster.data && kubeCluster.data.state !== "notInstalled"
        ? [
            {
              id: "kube-cluster-version",
              label: "Kubernetes version",
              hint: clusterVersionHint(kubeCluster.data),
              keywords: "kubernetes k3s version upgrade end of life support",
              render: () => <KubeClusterVersion />,
            } satisfies SettingRow,
            {
              id: "kube-cluster-metrics",
              label: "Run metrics-server",
              hint: metricsHint(kubeCluster.data),
              keywords: "metrics-server cpu memory usage top kubernetes",
              render: () => <KubeClusterMetrics />,
            } satisfies SettingRow,
            {
              id: "kube-cluster-context",
              label: "Add the quayside context to your kubeconfig",
              hint: kubeCluster.data.inKubeconfig ? "kubectl, Helm and your editor reach the cluster as quayside. It's added each time the cluster starts." : "It's added the next time the cluster starts.",
              keywords: "kubeconfig context kubectl helm",
              render: () => <KubeClusterSwitch field="addContext" label="Add the quayside context to your kubeconfig" />,
            } satisfies SettingRow,
            {
              id: "kube-cluster-autostart",
              label: "Start the cluster with Quayside",
              hint: autostartHint(kubeCluster.data),
              keywords: "kubernetes cluster start automatically startup",
              render: () => <KubeClusterSwitch field="startWithQuayside" label="Start the cluster with Quayside" />,
            } satisfies SettingRow,
          ]
        : []),
      {
        id: "kubectl",
        label: "kubectl",
        hint: kubectlHint(kubeCluster.data),
        keywords: "kubectl kubernetes cli download install",
        render: () => <KubectlActions />,
      },
      {
        id: "helm",
        label: "Helm",
        hint: helmHint(helm.data),
        keywords: "helm charts releases upgrade rollback install download",
        render: () => <HelmActions />,
      },
    ],
  };
}
