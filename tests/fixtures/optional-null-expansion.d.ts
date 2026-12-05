// An optional parameter that admits `null` adds no `null` arm to its
// callable's expansion, so `init` (lib.dom's
// `StorageEvent#initStorageEvent`) stays within the expansion limit; its
// `string | C` parameter still binds per arm.

declare class C {}
declare class SE {
  init(type: string, bubbles?: boolean, key?: string | null, oldValue?: string | null, url?: string | C, area?: C | null): void;
}
