import { createContext } from "react";

// What the chat can ask the app to do with the pictures it shows. `regenerate`
// takes {kind, key} and resolves to true when the picture was drawn again.
export const VisualActionsContext = createContext({ regenerate: null });
