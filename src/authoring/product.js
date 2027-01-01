// Build and preview must agree even when both editors exist in one checkout.
export const bloodCore = process.env.KEXEDIT_CORE === "blood";
export const bloodView = (process.env.KEXEDIT_CORE || process.env.KEXEDIT_VIEW) === "blood";
export const editorDirectory = bloodCore ? ".artifacts/blood/dist" : "dist";
