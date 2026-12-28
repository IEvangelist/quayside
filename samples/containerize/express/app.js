const express = require("express");
const logger = require("morgan");

const app = express();
app.use(logger("dev"));
app.use(express.static("public"));
app.get("/api/products", (req, res) => res.json([{ id: 1, name: "Crate" }]));

module.exports = app;
