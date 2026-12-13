import type { CoreModuleLoader, EngineExports } from "./types.js";

export type Instantiate = (
  getCoreModule: CoreModuleLoader,
  imports: any,
) => EngineExports | Promise<EngineExports>;

export declare const instantiate: Instantiate;
