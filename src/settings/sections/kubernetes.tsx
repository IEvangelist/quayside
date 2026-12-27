import { clusterHint, KubeClusterActions, KubeClusterLine, KubeClusterSwitch, KubectlActions, kubectlHint } from "../../components/KubeCluster";
import { useKubeCluster } from "../../lib/kube";
import type { SettingRow, SettingsSection } from "../types";

export const id = "kubernetes";
export const order = 80;

export function useSection(): SettingsSection {
  const kubeCluster = useKubeCluster();
  return {
    id,
    title: "Kubernetes",
    rows: [
      {
        id: "kube-cluster",
        label: "Quayside's cluster",
        hint: clusterHint(kubeCluster.data),
        keywords: "kubernetes k8s k3s cluster local kind minikube k3d wsl distro kubeconfig helm",
        preview: () => <KubeClusterLine />,
        render: () => <KubeClusterActions />,
      },
      ...(kubeCluster.data && kubeCluster.data.state !== "notInstalled"
        ? [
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
              hint: "It stops when Quayside quits either way.",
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
    ],
  };
}
