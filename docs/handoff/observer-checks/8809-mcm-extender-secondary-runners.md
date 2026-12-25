# Does MCM Extender install secondary runner files gx_mcmextender.txt or ln_mcmextender.txt?

Priority: P3
Needs: a staging install or mod archive of MCM Extender; read-only inspection of
`Data\NVSE\Plugins\Scripts\` (no DLL source)
Spec: #8809, [mcm.md](../../spec-notes/mcm.md) (§7.1)

`docs/spec-notes/mcm.md` §2.5 records `gr_mcmextender.txt` as `[observed]`. NVForever's
opt-in Native MCM runner filter (`fnv_game::mcm_shim::should_suppress_scriptrunner_file`)
also lists `gx_mcmextender.txt` and `ln_mcmextender.txt` as `[hypothesis]`.

In the original install / public MCM Extender release archive, list the filenames under
`Data\NVSE\Plugins\Scripts\` matching `*mcmextender*`.

Report: the exact MCM Extender version and the list of `*mcmextender*` scriptrunner
filenames present (confirming whether `gx_mcmextender.txt` and `ln_mcmextender.txt`
exist or if additional prefixes are used).
