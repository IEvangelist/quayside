import { Plus, Usb, X } from "lucide-react";
import { useId } from "react";
import { Input, Link, Text } from "react-aria-components";
import { supportOf, type EngineKind } from "../lib/api";
import { useEngine } from "../lib/engine";
import { useFeature } from "../lib/features";
import { T, useT, type Translate } from "../lib/i18n";
import { platform } from "../lib/platform";
import { attachedKey, deviceProblem, useEngineDevices, useUsbDevices, type VmDevice } from "../lib/usbDevices";
import { Button, IconButton } from "./ui";

/** One device row: the device where the engine runs, and where the container sees it. */
export interface DeviceRow {
  id: number;
  host: string;
  inside: string;
  /** Kept from a container being edited, when it isn't the default rwm. */
  permissions: string | null;
}

/** A device's name, from its own strings. */
function nameOf(t: Translate, d: VmDevice): string {
  if (d.product && d.manufacturer && !d.product.startsWith(d.manufacturer)) return `${d.manufacturer} ${d.product}`;
  return d.product ?? d.manufacturer ?? t("devicesField.unnamed", "USB device {{vid}}:{{pid}}", { vid: d.vid, pid: d.pid });
}

/**
 * The Run dialog's devices (`usb-devices` Labs flag): each row gives the container a device from
 * where the engine runs, at the same path or another one inside. The devices Quayside found are
 * one click away; any path under /dev can be typed.
 */
export function DevicesField({
  engine,
  rows,
  onChange,
  newRow,
  submitted,
}: {
  engine: EngineKind;
  rows: DeviceRow[];
  onChange: (rows: DeviceRow[]) => void;
  newRow: (host: string) => DeviceRow;
  submitted: boolean;
}) {
  const t = useT();
  const on = useFeature("usb-devices");
  const { activeInfo } = useEngine();
  const support = supportOf(activeInfo, "devices.usb");
  const unsupported = support?.support === "unsupported" ? support.reason : null;
  const usb = useUsbDevices({ enabled: on && !unsupported });
  // Windows' words from the start, before usbipd-win answers.
  const windows = (usb.data?.platform ?? platform) === "windows";
  const key = attachedKey(usb.data);
  const found = useEngineDevices(engine, key, on && !unsupported && !!usb.data && (!windows || key !== ""));
  const listId = useId();
  const nodes = (found.data?.devices ?? []).flatMap((d) => d.nodes.map((n) => ({ path: n.path, label: n.kind === "serial" ? t("devicesField.pick.serial", "{{name}}, serial port", { name: nameOf(t, d) }) : t("devicesField.pick.whole", "{{name}}, whole device", { name: nameOf(t, d) }), serial: n.kind === "serial" })));
  const picks = nodes.filter((n) => !rows.some((r) => r.host.trim() === n.path)).sort((a, b) => Number(b.serial) - Number(a.serial));
  const waiting = windows ? (usb.data?.devices ?? []).filter((d) => d.state === "shared") : [];
  const update = (id: number, patch: Partial<DeviceRow>) => onChange(rows.map((r) => (r.id === id ? { ...r, ...patch } : r)));

  return (
    <fieldset className="run-section" data-section="devices">
      <legend className="field-label">{t("devicesField.legend", "Devices")}</legend>
      <Text className="field-description">
        {unsupported ??
          found.data?.reason ??
          (windows ? (
            <T
              id="devicesField.hint.wsl"
              message="Give the container a USB device attached to WSL, such as a serial port at /dev/ttyUSB0. {{#link}}Attach one on the Devices page{{/link}}."
              values={{
                link: (text) => (
                  <Link className="link" href="/devices">
                    {text}
                  </Link>
                ),
              }}
            />
          ) : (
            t("devicesField.hint.local", "Give the container a device from this computer, such as a serial port at /dev/ttyUSB0.")
          ))}
      </Text>
      <datalist id={listId}>
        {nodes.map((n) => (
          <option key={n.path} value={n.path} label={n.label} />
        ))}
      </datalist>
      {rows.map((row) => {
        const problem = submitted || row.host ? deviceProblem(row.host, row.inside) : null;
        return (
          <div key={row.id} className="run-row-wrap">
            <div className="run-row run-row-device">
              <Input
                className="input mono"
                aria-label={t("devicesField.row.device", "Device")}
                // i18n-ignore: an example device path, typed as it is.
                placeholder="/dev/ttyUSB0…"
                list={listId}
                value={row.host}
                onChange={(e) => update(row.id, { host: e.target.value })}
                spellCheck={false}
                autoComplete="off"
                aria-invalid={!!problem || undefined}
              />
              <span className="subtle" aria-hidden="true">
                →
              </span>
              <Input
                className="input mono"
                aria-label={t("devicesField.row.inside", "Path in container")}
                placeholder={row.host.trim() ? `${row.host.trim()}…` : t("devicesField.row.samePath", "Same path…")}
                value={row.inside}
                onChange={(e) => update(row.id, { inside: e.target.value })}
                spellCheck={false}
                autoComplete="off"
              />
              <IconButton size="sm" label={t("devicesField.row.remove", "Remove device")} icon={X} onPress={() => onChange(rows.filter((r) => r.id !== row.id))} />
            </div>
            {problem && (
              <p className="field-error" role="alert">
                {problem}
              </p>
            )}
          </div>
        );
      })}
      {!unsupported && picks.length > 0 && (
        <div className="device-picks" role="group" aria-label={t("devicesField.picks", "Devices Quayside found")}>
          {picks.map((n) => (
            <Button key={n.path} size="sm" icon={Usb} onPress={() => onChange([...rows, newRow(n.path)])}>
              <span className="mono">{n.path}</span> <span className="subtle device-pick-label">{n.label}</span>
            </Button>
          ))}
        </div>
      )}
      {!unsupported && waiting.length > 0 && picks.length === 0 && (
        <p className="field-description">
          {waiting.length === 1 ? (
            <T
              id="devicesField.waiting.single"
              message="{{name}} is shared but not attached. Attach it on the {{#link}}Devices page{{/link}} to give it to a container."
              values={{
                name: waiting[0].name,
                link: (text) => (
                  <Link className="link" href="/devices">
                    {text}
                  </Link>
                ),
              }}
            />
          ) : (
            <T
              id="devicesField.waiting.several"
              message="{{count}} shared devices aren't attached. Attach them on the {{#link}}Devices page{{/link}} to give them to a container."
              values={{
                count: waiting.length,
                link: (text) => (
                  <Link className="link" href="/devices">
                    {text}
                  </Link>
                ),
              }}
            />
          )}
        </p>
      )}
      <Button size="sm" variant="quiet" icon={Plus} isDisabled={!!unsupported} onPress={() => onChange([...rows, newRow("")])}>
        {t("devicesField.add", "Add Device")}
      </Button>
    </fieldset>
  );
}
