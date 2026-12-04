export type ProjectKind =
  | "uniapp"
  | "uniappx_vapor"
  | "uniappx_vdom"
  | "uniappx"
  | string;

export interface ProjectKindMeta {
  label: string;
  shortLabel: string;
  color: string;
  sdkPlaceholder: string;
  sdkNotFound: string;
  sdkTooltip: string;
}

export function isUniAppXKind(kind?: string): boolean {
  return Boolean(kind && kind.startsWith("uniappx"));
}

export function matchesSdkKind(
  projectKind?: string,
  sdkKind?: string
): boolean {
  if (projectKind === "uniappx_vapor") {
    return sdkKind === "uniappx_vapor";
  }
  if (projectKind === "uniappx_vdom") {
    return sdkKind === "uniappx_vdom";
  }
  if (projectKind === "uniappx") {
    return Boolean(sdkKind && sdkKind.startsWith("uniappx"));
  }
  return !sdkKind || sdkKind === "uniapp";
}

export function getProjectKindMeta(kind?: string): ProjectKindMeta {
  switch (kind) {
    case "uniappx_vapor":
      return {
        label: "uni-app x · Vapor",
        shortLabel: "uni-app x (Vapor)",
        color: "purple",
        sdkPlaceholder: "绑定 uni-app x (Vapor) SDK",
        sdkNotFound: "暂无 uni-app x (Vapor) SDK，请在系统设置中导入",
        sdkTooltip:
          "绑定当前项目使用的 uni-app x (Vapor 蒸汽模式) Android 离线 SDK（已按工程类型过滤）",
      };
    case "uniappx_vdom":
      return {
        label: "uni-app x · VDOM",
        shortLabel: "uni-app x (VDOM)",
        color: "cyan",
        sdkPlaceholder: "绑定 uni-app x (VDOM) SDK",
        sdkNotFound: "暂无 uni-app x (VDOM) SDK，请在系统设置中导入",
        sdkTooltip:
          "绑定当前项目使用的 uni-app x (VDOM 模式) Android 离线 SDK（已按工程类型过滤）",
      };
    case "uniappx":
      return {
        label: "uni-app x",
        shortLabel: "uni-app x",
        color: "purple",
        sdkPlaceholder: "绑定 uni-app x SDK",
        sdkNotFound: "暂无 uni-app x SDK，请在系统设置中导入",
        sdkTooltip:
          "绑定当前项目使用的 uni-app x Android 离线 SDK（已按工程类型过滤）",
      };
    default:
      return {
        label: "uni-app",
        shortLabel: "uni-app",
        color: "blue",
        sdkPlaceholder: "绑定离线 SDK",
        sdkNotFound: "暂无 uni-app SDK，请在系统设置中导入",
        sdkTooltip:
          "绑定当前项目使用的 uni-app Android 离线 SDK（已按工程类型过滤）",
      };
  }
}
