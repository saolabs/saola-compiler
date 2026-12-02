s/this\.text('@endifafter')/this.text('\\n')/
/^                })$/{
s/$/,\
                this.text('after')/
}
