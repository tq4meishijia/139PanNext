export interface Crumb {
  name: string;
  path?: string;
  folderId?: string;
  nodeId?: string;
}

export function pushCrumb(stack: Crumb[], crumb: Crumb): Crumb[] {
  return [...stack, crumb];
}

export function sliceCrumbsTo(stack: Crumb[], index: number): Crumb[] {
  if (index < 0 || index >= stack.length) return stack;
  return stack.slice(0, index + 1);
}

export function currentCrumb(stack: Crumb[]): Crumb {
  return stack[stack.length - 1] || { name: '根目录', path: '/' };
}
